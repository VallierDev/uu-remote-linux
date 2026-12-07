//! Check the recorded host identity and signal an existing process.
use nix::errno::Errno;
use nix::sys::signal::{kill, Signal};
use nix::unistd::Pid;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy)]
pub(crate) enum BinaryMatch {
    Exact,
    // The desktop launcher also opens a host already started from a different install path.
    Name,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    Sent,
    NotRunning,
}

pub(crate) fn pid_path() -> PathBuf {
    crate::config::path().with_file_name("host.pid")
}

pub(crate) fn host_pid(expected: &Path, matching: BinaryMatch) -> Option<Pid> {
    host_pid_at(&pid_path(), expected, matching)
}

fn host_pid_at(path: &Path, expected: &Path, matching: BinaryMatch) -> Option<Pid> {
    let pid: libc::pid_t = std::fs::read_to_string(path).ok()?.trim().parse().ok()?;
    if pid <= 1 {
        return None;
    }

    let running = std::fs::read_link(format!("/proc/{pid}/exe")).ok()?;
    let matches = match matching {
        // A replaced executable reads back as " (deleted)" and fails the exact match.
        BinaryMatch::Exact => running == expected.canonicalize().ok()?,
        BinaryMatch::Name => expected
            .file_name()
            .is_some_and(|name| running.file_name() == Some(name)),
    };
    matches.then(|| Pid::from_raw(pid))
}

/// Ask the matching host to present its window. Sending the signal never starts a host.
pub(crate) fn try_open(expected: &Path, matching: BinaryMatch) -> io::Result<Outcome> {
    signal(expected, matching, Signal::SIGUSR1)
}

pub(crate) fn signal(
    expected: &Path,
    matching: BinaryMatch,
    signal: Signal,
) -> io::Result<Outcome> {
    signal_at(&pid_path(), expected, matching, signal)
}

fn signal_at(
    path: &Path,
    expected: &Path,
    matching: BinaryMatch,
    signal: Signal,
) -> io::Result<Outcome> {
    let Some(pid) = host_pid_at(path, expected, matching) else {
        return Ok(Outcome::NotRunning);
    };
    match kill(pid, signal) {
        Ok(()) => Ok(Outcome::Sent),
        Err(Errno::ESRCH) => Ok(Outcome::NotRunning),
        Err(error) => Err(io::Error::from_raw_os_error(error as i32)),
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::io::BufRead;
    use std::process::{Command, Stdio};

    #[test]
    fn validates_the_host_before_signaling_and_checks_again_on_open() {
        let dir = std::env::temp_dir().join(format!("uu-host-show-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pid_file = dir.join("host.pid");

        let mut child = Command::new("sh")
            .args(["-c", "trap '' USR1; echo ready; read line"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut ready = String::new();
        std::io::BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut ready)
            .unwrap();
        assert_eq!(ready.trim(), "ready");
        let exe = std::fs::read_link(format!("/proc/{}/exe", child.id())).unwrap();

        let open =
            |expected: &Path| signal_at(&pid_file, expected, BinaryMatch::Exact, Signal::SIGUSR1);
        assert_eq!(open(&exe).unwrap(), Outcome::NotRunning);
        for pid in ["-1", "0", "1", "bad"] {
            std::fs::write(&pid_file, pid).unwrap();
            assert_eq!(open(&exe).unwrap(), Outcome::NotRunning);
        }

        std::fs::write(&pid_file, child.id().to_string()).unwrap();
        assert_eq!(
            open(&std::env::current_exe().unwrap()).unwrap(),
            Outcome::NotRunning
        );
        let other_exe = dir.join(exe.file_name().unwrap());
        std::fs::copy(&exe, &other_exe).unwrap();
        assert_eq!(open(&other_exe).unwrap(), Outcome::NotRunning);
        assert!(host_pid_at(&pid_file, &other_exe, BinaryMatch::Name).is_some());

        assert!(host_pid_at(&pid_file, &exe, BinaryMatch::Exact).is_some());
        assert_eq!(open(&exe).unwrap(), Outcome::Sent);
        std::fs::remove_file(&pid_file).unwrap();
        assert_eq!(open(&exe).unwrap(), Outcome::NotRunning);

        std::fs::write(&pid_file, child.id().to_string()).unwrap();
        drop(child.stdin.take());
        use nix::sys::wait::{waitid, Id, WaitPidFlag};
        let child_pid = Pid::from_raw(child.id() as libc::pid_t);
        waitid(
            Id::Pid(child_pid),
            WaitPidFlag::WEXITED | WaitPidFlag::WNOWAIT,
        )
        .unwrap();
        assert_eq!(open(&exe).unwrap(), Outcome::NotRunning);
        child.wait().unwrap();

        std::fs::remove_file(pid_file).unwrap();
        std::fs::remove_file(other_exe).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }
}
