//! Viewer-only proxy preference, independent of both host policy and SDL session preferences.
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

fn path() -> PathBuf { crate::config::path().with_file_name("viewer-proxy") }

fn read(path: &Path) -> io::Result<bool> {
    let value = match fs::read_to_string(path) {
        Ok(value) => value,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    match value.trim() {
        "direct" => Ok(false),
        "environment" => Ok(true),
        _ => Err(io::ErrorKind::InvalidData.into()),
    }
}

pub(crate) fn restore() {
    if crate::auth::proxy_override().is_some() { return; }
    match read(&path()) {
        Ok(enabled) => crate::auth::PROXY_DEFAULT.store(enabled, Ordering::Relaxed),
        Err(error) => log::warn!("Cannot read viewer proxy setting: {:?}", error.kind()),
    }
}

fn write(path: &Path, enabled: bool) -> io::Result<()> {
    if let Some(dir) = path.parent() { fs::create_dir_all(dir)?; }
    let tmp = path.with_file_name(format!(".viewer-proxy-{:016x}", rand::random::<u64>()));
    let mut file = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp)?;
    let value = if enabled { b"environment\n".as_slice() } else { b"direct\n".as_slice() };
    let result = file.write_all(value).and_then(|()| fs::rename(&tmp, path));
    if result.is_err() { let _ = fs::remove_file(tmp); }
    result
}

pub(super) fn set(enabled: bool) -> io::Result<()> {
    if crate::auth::proxy_override().is_some() { return Err(io::ErrorKind::PermissionDenied.into()); }
    write(&path(), enabled)?;
    crate::auth::PROXY_DEFAULT.store(enabled, Ordering::Relaxed);
    Ok(())
}

// QR login runs in the companion host binary, which does not read the viewer preference.
pub(crate) fn login_env() -> &'static str {
    if crate::auth::proxy_enabled() { "1" } else { "0" }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn proxy_prefers_process_then_env_conf_then_saved_choice() {
        const EXPECTED: &str = "UU_TEST_PROXY_EXPECTED";
        if let Ok(expected) = std::env::var(EXPECTED) {
            assert!(crate::env_conf::load(false).is_empty());
            restore();
            assert_eq!(login_env(), expected);
            return;
        }
        let dir = std::env::temp_dir().join(format!("uu-proxy-precedence-{:016x}", rand::random::<u64>()));
        fs::create_dir(&dir).unwrap();
        let env_conf = dir.join("env.conf");
        let preference = dir.join("viewer-proxy");
        let app = std::env::current_exe().unwrap();
        for (saved, file, process, expected) in [
            (false, "", None, "0"),
            (true, "", None, "1"),
            (true, "UU_USE_PROXY=0", None, "0"),
            (false, "UU_USE_PROXY=1", Some("0"), "0"),
            (false, "UU_USE_PROXY=0", Some("on"), "1"),
        ] {
            write(&preference, saved).unwrap();
            fs::write(&env_conf, file).unwrap();
            let mut probe = std::process::Command::new(&app);
            probe.args(["--exact", "viewer::proxy::tests::proxy_prefers_process_then_env_conf_then_saved_choice"])
                .env("UU_CONFIG", dir.join("config.json")).env(EXPECTED, expected).env_remove("UU_USE_PROXY");
            if let Some(value) = process { probe.env("UU_USE_PROXY", value); }
            let result = probe.output().unwrap();
            assert!(result.status.success(), "proxy precedence check failed");
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn preference_roundtrips_without_modifying_hud_settings() {
        let dir = std::env::temp_dir().join(format!("uu-viewer-proxy-{:016x}", rand::random::<u64>()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("viewer-proxy");
        let hud = dir.join("viewer.json");
        fs::write(&hud, r#"{"volume":42}"#).unwrap();
        assert!(!read(&path).unwrap());
        write(&path, true).unwrap();
        assert!(read(&path).unwrap());
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        write(&path, false).unwrap();
        assert!(!read(&path).unwrap());
        assert_eq!(fs::read_to_string(hud).unwrap(), r#"{"volume":42}"#);
        fs::write(&path, "invalid").unwrap();
        assert_eq!(read(&path).unwrap_err().kind(), io::ErrorKind::InvalidData);

        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        assert!(write(&path, true).is_err());
        assert!(path.is_dir());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2, "failed writes clean up temporary files");
        fs::remove_dir_all(dir).unwrap();
    }
}
