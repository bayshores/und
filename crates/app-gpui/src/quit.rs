//! What happens to the agents the app started when the app quits or a
//! window closes.
//!
//! When the app quits, from the menu, with Cmd-Q, or when the system ends
//! it as the person logs out, `und_core::agents::stop_all` stops every
//! agent it started, with every program those agents started, and
//! removes their task folders. A window that closes stops only its own
//! agent (`ShellWindow::stop_explain`): the app may go on with other
//! windows. A crash or a kill is covered by `und_core::agents` itself.

use gpui::App;

/// Stops every agent the app started, and everything they started, as
/// the app quits. Called once, when the app starts.
pub fn stop_agents_on_quit(cx: &App) {
    cx.on_app_quit(|_| {
        und_core::agents::stop_all();
        async {}
    })
    .detach();
}

#[cfg(test)]
mod tests {
    //! This test program plays the app, the agent, and a program the
    //! agent starts: the tests named `plays_...` do nothing unless the test
    //! that starts them set `ROLE`. The app runs in a process of its own,
    //! because no agent starts after `stop_all` in a process.

    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use gpui::TestAppContext;
    use und_core::agents::{run, AgentCommand, Limits, RunError};

    /// Which part this run of the test program plays.
    const ROLE: &str = "UND_TEST_ROLE";
    /// Where the agent writes its id, its child's id and its task folder.
    const NOTES: &str = "UND_TEST_NOTES";

    /// A net against a test that would hang. What is checked is that the
    /// programs end, not how fast.
    const SAFETY_NET: Duration = Duration::from_secs(60);

    /// This test program, set to run only the test `name` of this module.
    fn this_program(name: &str) -> std::process::Command {
        let mut command = std::process::Command::new(std::env::current_exe().unwrap());
        command.args([
            "--exact",
            &format!("quit::tests::{name}"),
            "--nocapture",
            "--test-threads=1",
        ]);
        command
    }

    #[cfg(unix)]
    fn process_exists(pid: u32) -> bool {
        std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }

    #[cfg(windows)]
    fn process_exists(pid: u32) -> bool {
        let output = std::process::Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH"])
            .output()
            .unwrap();
        String::from_utf8_lossy(&output.stdout)
            .split_whitespace()
            .any(|word| word == pid.to_string())
    }

    /// Waits until none of `pids` runs, within the safety net.
    fn all_gone(pids: &[u32]) -> bool {
        let net = Instant::now() + SAFETY_NET;
        while pids.iter().any(|pid| process_exists(*pid)) {
            if Instant::now() >= net {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        true
    }

    /// The agent's id, its child's id and its task folder, once it wrote
    /// them.
    fn agent_notes(notes: &Path) -> (u32, u32, PathBuf) {
        let net = Instant::now() + SAFETY_NET;
        while !notes.exists() && Instant::now() < net {
            std::thread::sleep(Duration::from_millis(5));
        }
        let text = fs::read_to_string(notes).expect("the fake agent wrote its notes");
        let lines: Vec<&str> = text.lines().collect();
        (
            lines[0].parse().unwrap(),
            lines[1].parse().unwrap(),
            PathBuf::from(lines[2]),
        )
    }

    #[test]
    fn quitting_the_app_stops_the_agent_and_its_child_and_removes_the_task_folder() {
        let work = std::env::temp_dir().join(format!("und-app-quit-{}", std::process::id()));
        let _ = fs::remove_dir_all(&work);
        fs::create_dir_all(&work).unwrap();
        let output = this_program("plays_the_app_that_quits")
            .env(ROLE, "app")
            .env(NOTES, work.join("notes.txt"))
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        let said = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.status.success(), "{said}");
        assert!(said.contains("1 passed"), "{said}");
        fs::remove_dir_all(&work).unwrap();
    }

    /// The app: an agent runs, and the app quits.
    #[gpui::test]
    fn plays_the_app_that_quits(cx: &mut TestAppContext) {
        if std::env::var(ROLE).as_deref() != Ok("app") || std::env::var_os("UND_TASK").is_some() {
            return;
        }
        let notes = PathBuf::from(std::env::var_os(NOTES).unwrap());
        cx.update(|cx| super::stop_agents_on_quit(cx));
        let agent = AgentCommand::Other(vec![
            std::env::current_exe()
                .unwrap()
                .to_str()
                .unwrap()
                .to_string(),
            "--exact".into(),
            "quit::tests::plays_the_agent".into(),
            "--nocapture".into(),
            "--test-threads=1".into(),
        ]);
        let cancel = Arc::new(AtomicBool::new(false));
        let running = std::thread::spawn({
            let cancel = Arc::clone(&cancel);
            move || {
                run(
                    &agent,
                    "task",
                    Limits::with_timeout(Duration::from_secs(600)),
                    &cancel,
                    |_| {},
                )
            }
        });
        let (agent, child, folder) = agent_notes(&notes);
        assert!(process_exists(agent) && process_exists(child));
        assert!(folder.exists());

        cx.quit();
        assert!(!folder.exists(), "the task folder stayed");
        assert!(all_gone(&[agent, child]), "a program outlived the app");
        let result = running.join().unwrap();
        assert!(
            matches!(result, Err(RunError::Cancelled { .. })),
            "{result:?}"
        );
    }

    /// The agent: starts a child, writes its notes and waits.
    #[test]
    fn plays_the_agent() {
        let (Some(notes), Some("1")) = (
            std::env::var_os(NOTES),
            std::env::var("UND_TASK").ok().as_deref(),
        ) else {
            return;
        };
        if std::env::var(ROLE).as_deref() == Ok("child") {
            return;
        }
        let mut child = this_program("plays_the_agents_child")
            .env(ROLE, "child")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let here = std::env::current_dir().unwrap();
        let notes = PathBuf::from(notes);
        let part = notes.with_extension("part");
        fs::write(
            &part,
            format!(
                "{}\n{}\n{}\n",
                std::process::id(),
                child.id(),
                here.display()
            ),
        )
        .unwrap();
        fs::rename(&part, &notes).unwrap();
        std::thread::sleep(Duration::from_secs(600));
        let _ = child.kill();
        let _ = child.wait();
    }

    /// A program the agent started.
    #[test]
    fn plays_the_agents_child() {
        if std::env::var(ROLE).as_deref() == Ok("child") {
            std::thread::sleep(Duration::from_secs(600));
        }
    }
}
