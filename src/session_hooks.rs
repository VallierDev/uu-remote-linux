use std::{collections::HashMap, process::Stdio, time::Duration};
use tokio::process::Command;
use tokio::sync::watch;
use tokio::time::{timeout_at, Instant};

const BEGIN_BUDGET: Duration = Duration::from_secs(5);
const COMMAND_TIMEOUT: Duration = Duration::from_secs(3);
const BACKGROUND_BUDGET: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SessionKind { Account, Assist, Unknown }

impl SessionKind {
    fn as_str(self) -> &'static str {
        match self { Self::Account => "account", Self::Assist => "assist", Self::Unknown => "unknown" }
    }
}

/// Recent, allowed assist challenges in this room. These only label the hook context.
#[derive(Default)]
pub(crate) struct SessionKinds {
    assist_controls: HashMap<String, std::time::Instant>,
}

impl SessionKinds {
    pub fn approved_assist(&mut self, control: String) {
        self.prune();
        if self.assist_controls.len() < 32 {
            self.assist_controls.insert(control, std::time::Instant::now() + Duration::from_secs(300));
        }
    }

    pub fn classify(&mut self, guest_room: bool, app_control: Option<&str>) -> SessionKind {
        self.prune();
        if guest_room || app_control.is_some_and(|id| self.assist_controls.contains_key(id)) {
            SessionKind::Assist
        } else if self.assist_controls.is_empty() {
            SessionKind::Account
        } else {
            SessionKind::Unknown
        }
    }

    fn prune(&mut self) {
        let now = std::time::Instant::now();
        self.assist_controls.retain(|_, expires| *expires > now);
    }
}

#[derive(Default, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(crate) struct Hooks {
    pub session_begin: Vec<String>,
    pub session_end: Vec<String>,
    pub lock: Vec<String>,
}

impl std::fmt::Debug for Hooks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Hooks").field("session_begin", &self.session_begin.len())
            .field("session_end", &self.session_end.len()).field("lock", &self.lock.len()).finish()
    }
}

pub(crate) type Completion = watch::Receiver<()>;

/// Called while holding the host state lock to order last-peer cleanup and the next first peer.
/// Dropping the sender also releases waiters if the runtime stops the task.
pub(crate) fn enqueue(
    previous: Option<Completion>,
    job: impl std::future::Future<Output = ()> + Send + 'static,
) -> Completion {
    let (done, receiver) = watch::channel(());
    tokio::spawn(async move {
        wait(previous).await;
        job.await;
        drop(done);
    });
    receiver
}

pub(crate) async fn wait(completion: Option<Completion>) {
    if let Some(mut completion) = completion {
        let _ = completion.changed().await;
    }
}

pub(crate) async fn lock(commands: &[String], kind: SessionKind) -> bool {
    if commands.is_empty() {
        let mut command = Command::new("loginctl");
        command.arg("lock-session").stdin(Stdio::null()).stdout(Stdio::null())
            .stderr(Stdio::null()).kill_on_drop(true);
        return matches!(timeout_at(Instant::now() + COMMAND_TIMEOUT, command.status()).await,
            Ok(Ok(status)) if status.success());
    }
    run("lock", commands, kind, Instant::now() + BACKGROUND_BUDGET).await
}

pub(crate) async fn begin(commands: &[String], kind: SessionKind) {
    run("session_begin", commands, kind, Instant::now() + BEGIN_BUDGET).await;
}

pub(crate) async fn end(commands: &[String], kind: SessionKind) {
    run("session_end", commands, kind, Instant::now() + BACKGROUND_BUDGET).await;
}

async fn run(
    event: &str, commands: &[String], kind: SessionKind, deadline: Instant,
) -> bool {
    let mut ok = true;
    for (index, command) in commands.iter().enumerate() {
        let start = Instant::now();
        let number = index + 1;
        if start >= deadline {
            log::warn!("Hook {event} command {number}: exit=deadline elapsed_ms=0");
            return false;
        }
        let exit = run_command(command, kind, deadline.min(start + COMMAND_TIMEOUT)).await;
        let elapsed = start.elapsed().as_millis();
        match exit {
            Ok(Some(0)) => log::debug!("Hook {event} command {number}: exit=0 elapsed_ms={elapsed}"),
            other => {
                ok = false;
                log::warn!("Hook {event} command {number}: exit={other:?} elapsed_ms={elapsed}");
            }
        }
    }
    ok
}

async fn run_command(
    script: &str, kind: SessionKind, deadline: Instant,
) -> Result<Option<i32>, &'static str> {
    let mut command = Command::new("sh");
    command.arg("-c").arg(script).env("UU_SESSION_TYPE", kind.as_str())
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
        .process_group(0).kill_on_drop(true);
    for (key, _) in std::env::vars_os() {
        if key.to_str().is_some_and(crate::env_conf::credential) { command.env_remove(key); }
    }
    let mut child = command.spawn().map_err(|_| "spawn")?;
    let group = child.id();
    match timeout_at(deadline, child.wait()).await {
        Ok(status) => status.map(|status| status.code()).map_err(|_| "wait"),
        Err(_) => {
            // Kill the whole command pipeline, including children of sh.
            if let Some(pid) = group {
                use nix::{sys::signal::{killpg, Signal}, unistd::Pid};
                let _ = killpg(Pid::from_raw(pid as i32), Signal::SIGKILL);
            }
            let _ = child.kill().await;
            Err("timeout")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_guest_and_matching_challenges_without_guessing_when_ambiguous() {
        let mut kinds = SessionKinds::default();
        assert_eq!(kinds.classify(true, None), SessionKind::Assist);
        assert_eq!(kinds.classify(false, Some("account")), SessionKind::Account);
        kinds.approved_assist("challenge".into());
        assert_eq!(kinds.classify(false, Some("challenge")), SessionKind::Assist);
        assert_eq!(kinds.classify(false, Some("unmatched")), SessionKind::Unknown);
        kinds.assist_controls.insert("challenge".into(), std::time::Instant::now());
        assert_eq!(kinds.classify(false, Some("account")), SessionKind::Account);
    }

    #[tokio::test]
    async fn hook_failure_does_not_skip_the_next_command() {
        let script = "[ \"$UU_SESSION_TYPE\" = assist ] && exit 29; exit 31";
        assert_eq!(
            run_command(script, SessionKind::Assist, Instant::now() + COMMAND_TIMEOUT).await,
            Ok(Some(29)),
        );

        let dir = std::env::temp_dir().join(format!("uu-hooks-{}-{}", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir(&dir).unwrap();
        let marker = dir.join("marker");
        let quoted_marker = format!("'{}'", marker.display().to_string().replace('\'', "'\"'\"'"));
        let commands = vec!["exit 17".into(), format!("printf '%s' \"$UU_SESSION_TYPE\" > {quoted_marker}")];
        let ok = run("session_begin", &commands, SessionKind::Account, Instant::now() + BEGIN_BUDGET).await;
        let result = std::fs::read_to_string(marker);
        std::fs::remove_dir_all(dir).unwrap();
        assert!(!ok);
        assert_eq!(result.unwrap(), "account");
    }

    #[tokio::test]
    async fn hung_hook_releases_the_begin_gate() {
        let deadline = Instant::now() + Duration::from_millis(100);
        let result = run_command("sleep 30 & wait", SessionKind::Account, deadline).await;
        assert_eq!(result, Err("timeout"));
        assert!(deadline.elapsed() < Duration::from_secs(2));
    }

    #[tokio::test]
    async fn end_and_next_begin_are_ordered() {
        let (release, blocked) = tokio::sync::oneshot::channel();
        let (event, mut events) = tokio::sync::mpsc::unbounded_channel();
        let ending = event.clone();
        let end = enqueue(None, async move {
            let _ = blocked.await;
            ending.send("end").unwrap();
        });
        let begin = enqueue(Some(end), async move { event.send("begin").unwrap(); });
        assert!(events.try_recv().is_err());
        release.send(()).unwrap();
        wait(Some(begin)).await;
        assert_eq!(events.try_recv().unwrap(), "end");
        assert_eq!(events.try_recv().unwrap(), "begin");
    }
}
