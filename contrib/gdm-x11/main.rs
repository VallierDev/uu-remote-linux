// Opt-in local adapter for a GDM Xorg greeter. Neither side runs as root.
use std::{
    env, fs, io,
    os::unix::{fs::FileTypeExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    thread::sleep,
    time::Duration,
};

const BASE: &str = "/run/uuremote-gdm";

fn invalid(s: &str) -> io::Error { io::Error::new(io::ErrorKind::InvalidData, s) }

fn output(program: &str, args: &[&str]) -> Option<String> {
    let result = Command::new(program).args(args).stderr(Stdio::null()).output().ok()?;
    result.status.success().then(|| String::from_utf8_lossy(&result.stdout).trim().to_owned())
}

fn local_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn greeter(props: &str) -> bool {
    ["Class=greeter", "Type=x11", "Seat=seat0", "Active=yes", "Remote=no", "Name=gdm"]
        .iter().all(|p| props.lines().any(|line| line == *p))
}

#[derive(Debug, PartialEq)]
enum Source { Greeter, Desktop }

fn classify(props: &str, uid: &str) -> Option<Source> {
    if greeter(props) { return Some(Source::Greeter); }
    let owner = format!("User={uid}");
    if ["Class=user", "Type=x11", "Seat=seat0", "Active=yes", "Remote=no", &owner]
        .iter().all(|p| props.lines().any(|l| l == *p)) { Some(Source::Desktop) } else { None }
}

fn active_source(uid: &str) -> Option<(String, Source)> {
    let id = output("loginctl", &["show-seat", "seat0", "-p", "ActiveSession", "--value"])?;
    if !local_id(&id) { return None; }
    let props = output("loginctl", &["show-session", &id, "-p", "Class", "-p", "Type",
        "-p", "Seat", "-p", "Active", "-p", "Remote", "-p", "Name", "-p", "User"])?;
    Some((id, classify(&props, uid)?))
}

fn dimensions(s: &str) -> Option<&str> {
    let (w, h) = s.split_once('x')?;
    [w, h].iter().all(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit())
        && v.parse::<u32>().is_ok_and(|n| (1..=16384).contains(&n))).then_some(s)
}

fn endpoint(id: &str) -> PathBuf { Path::new(BASE).join(format!("seat0-{id}.sock")) }

fn publisher(socket: &Path) -> Command {
    let mut cmd = Command::new("/usr/bin/X0tigervnc");
    cmd.args(["-rfbport=-1", "-UseIPv4=0", "-UseIPv6=0", "-rfbunixmode=432",
        "-SecurityTypes=None", "-AcceptSetDesktopSize=0", "-FrameRate=30", "-rfbunixpath"])
        .arg(socket);
    cmd
}

fn runtime() -> io::Result<PathBuf> {
    env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).ok_or_else(|| invalid("missing runtime directory"))
}

fn source_socket(id: &str, source: &Source) -> io::Result<PathBuf> {
    Ok(match source {
        Source::Greeter => endpoint(id),
        Source::Desktop => runtime()?.join(format!("uuremote-desktop-{id}.sock")),
    })
}

fn publish(source: Source) -> io::Result<()> {
    let uid = output("id", &["-u"]).ok_or_else(|| invalid("missing uid"))?;
    let id = match source {
        Source::Greeter => {
            if output("id", &["-un"]).as_deref() != Some("gdm") { return Err(invalid("requires GDM")); }
            env::var("XDG_SESSION_ID").ok().or_else(|| output("loginctl", &["show-session", "self", "-p", "Id", "--value"]))
        }
        Source::Desktop => output("loginctl", &["show-user", &uid, "-p", "Display", "--value"]),
    }.filter(|id| local_id(id)).ok_or_else(|| invalid("no graphical login session"))?;
    use std::os::unix::fs::PermissionsExt;
    let socket = source_socket(&id, &source)?;
    let selected = || active_source(&uid).is_some_and(|current| current.0 == id && current.1 == source);
    loop {
        while !selected() { sleep(Duration::from_millis(500)); }
        let info = output("xdpyinfo", &[]).ok_or_else(|| invalid("greeter X11 display unavailable"))?;
        let size = info.lines().find_map(|l| l.trim().strip_prefix("dimensions:"))
            .and_then(|s| s.split_whitespace().next()).and_then(dimensions)
            .ok_or_else(|| invalid("invalid greeter dimensions"))?;
        let tmp = socket.with_extension("size.new");
        fs::write(&tmp, size)?;
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o640))?;
        fs::rename(tmp, socket.with_extension("size"))?;
        let _ = fs::remove_file(&socket);
        let mut cmd = publisher(&socket);
        if source == Source::Desktop { cmd.arg("-FrameRate=60"); }
        let mut bridge = cmd.spawn()?;
        loop {
            sleep(Duration::from_millis(500));
            if bridge.try_wait()?.is_some() { break; }
            if !selected() {
                let _ = bridge.kill(); bridge.wait()?; break;
            }
        }
        let _ = fs::remove_file(&socket);
        sleep(Duration::from_secs(1));
    }
}

fn ready_socket(uid: &str) -> Option<PathBuf> {
    let (id, source) = active_source(uid)?;
    let socket = source_socket(&id, &source).ok()?;
    fs::symlink_metadata(&socket).ok()?.file_type().is_socket().then_some(socket)
}

fn wait_for_previous_host() -> io::Result<()> {
    // With a live upgrade, systemd keeps the old desktop ExecStart until it exits.
    let raw = output("systemctl", &["--user", "show", "uuremote-native.service", "-p", "MainPID", "--value"])
        .ok_or_else(|| invalid("cannot inspect the desktop service"))?;
    let pid = raw.parse::<u32>().map_err(|_| invalid("invalid desktop service PID"))?;
    if pid != 0 {
        let exe = PathBuf::from(format!("/proc/{pid}/exe"));
        while fs::read_link(&exe).ok().as_deref() == Some(Path::new("/usr/bin/uuremote-server")) {
            sleep(Duration::from_secs(2));
        }
    }
    Ok(())
}

fn private_display() -> io::Result<()> {
    wait_for_previous_host()?;
    let uid = output("id", &["-u"]).ok_or_else(|| invalid("missing uid"))?;
    let mut size = "1920x1080".to_owned();
    for _ in 0..20 {
        if let Some(raw) = ready_socket(&uid).and_then(|p| fs::read_to_string(p.with_extension("size")).ok()) {
            if let Some(valid) = dimensions(&raw) { size = valid.to_owned(); break; }
        }
        sleep(Duration::from_millis(500));
    }
    Err(Command::new("/usr/bin/xvfb-run").args(["-a", "-s", &format!("-screen 0 {size}x24 -noreset -s 0")])
        .arg(env::current_exe()?).arg("serve").exec())
}

fn viewer(socket: &Path) -> Command {
    let mut cmd = Command::new("/usr/bin/xtigervncviewer");
    cmd.args(["-FullScreen=1", "-RemoteResize=0", "-MenuKey=", "-ReconnectOnError=0",
        "-AlertOnFatalError=0", "-SecurityTypes=None", "-NoJPEG=1"]);
    if socket.file_name().is_some_and(|s| s.to_string_lossy().starts_with("uuremote-desktop-")) {
        cmd.args(["-SendClipboard=1", "-AcceptClipboard=1"]);
    } else {
        cmd.args(["-SendClipboard=0", "-AcceptClipboard=0"]);
    }
    cmd.arg(socket);
    cmd
}

// Only the local viewer follows the seat. The UU peer, encoder and virtual X server
// stay alive even while GDM has exited and the user's display is not ready.
struct LocalViewer { socket: PathBuf, child: Child }

impl Drop for LocalViewer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn follow_seat(host: &mut Child, mut source: impl FnMut() -> Option<PathBuf>) -> io::Result<ExitStatus> {
    let mut view: Option<LocalViewer> = None;
    loop {
        if let Some(status) = host.try_wait()? { return Ok(status); }
        let next = source();
        if let Some(current) = &mut view {
            if Some(&current.socket) != next.as_ref() || current.child.try_wait()?.is_some() {
                view = None;
            }
        }
        if view.is_none() {
            if let Some(socket) = next {
                match viewer(&socket).spawn() {
                    Ok(child) => view = Some(LocalViewer { socket, child }),
                    Err(e) => eprintln!("Local display viewer unavailable: {e}"),
                }
            }
        }
        sleep(Duration::from_millis(500));
    }
}

fn serve() -> io::Result<()> {
    let uid = output("id", &["-u"]).ok_or_else(|| invalid("missing uid"))?;
    let mut host = Command::new("/usr/bin/uuremote-server")
        .env("UU_DESKTOP_BACKEND", "x11").env("UU_INPUT_BACKEND", "native")
        .env("UU_REMOTE_ASSIST", "0").env("UU_LOGIN_WINDOW", "0")
        .env("UU_DESKTOP_RESIZE", "0").env("UU_GAMEPAD", "0")
        .env("UU_WALLPAPER_UPLOAD", "0").env("XDG_SESSION_TYPE", "x11")
        .env_remove("WAYLAND_DISPLAY").spawn()?;
    follow_seat(&mut host, || ready_socket(&uid))?;
    Err(invalid("UU host exited"))
}

fn main() -> io::Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    match args.as_slice() {
        [a] if a == "publish" => publish(Source::Greeter),
        [a] if a == "desktop" => publish(Source::Desktop),
        [a] if a == "host" => private_display(),
        [a] if a == "serve" => serve(),
        _ => Err(invalid("expected publish, desktop, serve or host")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_active_local_gdm_x11() {
        let props = "Name=gdm\nType=x11\nSeat=seat0\nClass=greeter\nActive=yes\nRemote=no";
        assert!(greeter(props));
        for word in props.lines() { assert!(!greeter(&props.replace(word, ""))); }
        assert!(!local_id("../1"));
        assert!(local_id("c4"));
        assert_eq!(dimensions("1920x1080"), Some("1920x1080"));
        for bad in ["0x5", "800x600 -ac", "99999x7", "xx"] { assert!(dimensions(bad).is_none()); }
    }

    #[test]
    fn desktop_requires_active_local_seat_owner() {
        let props = "User=1000\nType=x11\nSeat=seat0\nClass=user\nActive=yes\nRemote=no";
        assert_eq!(classify(props, "1000"), Some(Source::Desktop));
        assert_eq!(classify(props, "1001"), None);
        for word in props.lines() { assert_eq!(classify(&props.replace(word, ""), "1000"), None); }
    }

    #[test]
    #[ignore]
    fn handoff_stream() {
        let dir = PathBuf::from(env::var_os("UU_TEST_DIR").unwrap());
        let mut host = Command::new("/usr/bin/uuremote-server")
            .args(["desktop-video-probe"]).arg(dir.join("handoff.h264"))
            .env("UU_PROBE_FRAMES", "420").env("UU_VIDEO_ENCODER", "cpu").spawn().unwrap();
        let status = follow_seat(&mut host, || {
            fs::read_link(dir.join("selected")).ok().filter(|p| p.exists())
        }).unwrap();
        assert!(status.success());
    }

    // The offline harness uses the exact commands shipped with the adapter.
    #[test]
    #[ignore]
    fn bridge_process() {
        let socket = PathBuf::from(env::var_os("UU_TEST_SOCKET").unwrap());
        let cmd = match env::var("UU_TEST_ROLE").unwrap().as_str() {
            "source" => publisher(&socket),
            "viewer" => viewer(&socket),
            _ => panic!("invalid test role"),
        };
        panic!("{}", { let mut cmd = cmd; cmd.exec() });
    }
}
