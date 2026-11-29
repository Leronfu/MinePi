use super::state::{LinuxProcessInspector, ProcessInspector};
use super::ServerInstance;
use std::fs::OpenOptions;
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use thiserror::Error;
use tokio::process::Command;
use tracing::{info, warn};

#[derive(Debug, Error)]
pub enum RunnerError {
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),

    #[error("Missing start script in {0:?}")]
    MissingStartScript(PathBuf),

    #[error("Failed to launch detached server process: {0}")]
    LaunchFailed(String),

    #[error("Server process PID was not recorded after launch")]
    PidNotRecorded,
}

pub fn runtime_dir(server_dir: &Path) -> PathBuf {
    server_dir.join(".minepi")
}

pub fn console_in_path(server_dir: &Path) -> PathBuf {
    runtime_dir(server_dir).join("console.in")
}

pub fn console_out_path(server_dir: &Path) -> PathBuf {
    runtime_dir(server_dir).join("console.out")
}

pub fn pid_file_path(server_dir: &Path) -> PathBuf {
    runtime_dir(server_dir).join("server.pid")
}

/// Checks whether `systemd-run --user` is available in the current session.
pub async fn is_systemd_user_available() -> bool {
    match Command::new("systemd-run")
        .args(["--user", "--version"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await
    {
        Ok(s) if s.success() => Command::new("systemctl")
            .args(["--user", "is-system-running"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await
            .is_ok(),
        _ => false,
    }
}

async fn is_linger_enabled(user: &str) -> bool {
    let out = Command::new("loginctl")
        .args(["show-user", user, "-p", "Linger", "--value"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .await;
    matches!(out, Ok(o) if o.status.success() && String::from_utf8_lossy(&o.stdout).trim() == "yes")
}

/// Checks if `systemd-logind` lingering is enabled for the current user, and tries to enable it.
/// Without linger, `systemd --user` stops all user services when the last SSH session disconnects.
async fn ensure_user_linger() -> bool {
    let Ok(user) = std::env::var("USER") else {
        return false;
    };
    if is_linger_enabled(&user).await {
        return true;
    }

    let _ = Command::new("loginctl")
        .args(["enable-linger", &user])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await;

    is_linger_enabled(&user).await
}

/// Launches a Minecraft server in a detached session that survives SSH disconnects and MinePi exits.
/// Uses a `systemd-run --user` transient service when linger is active, falling back to `setsid` + `SIGHUP` trap.
pub async fn start_server_detached(server: &ServerInstance) -> Result<u32, RunnerError> {
    let start_sh = server.path.join("start.sh");
    if !start_sh.is_file() {
        return Err(RunnerError::MissingStartScript(start_sh));
    }

    let rt_dir = runtime_dir(&server.path);
    std::fs::create_dir_all(&rt_dir)?;

    let cin = console_in_path(&server.path);
    let cout = console_out_path(&server.path);
    let pid_file = pid_file_path(&server.path);

    // Truncate/initialize console.in and remove stale pid file
    std::fs::write(&cin, "")?;
    if pid_file.exists() {
        let _ = std::fs::remove_file(&pid_file);
    }

    let base_cmd = format!(
        "trap '' HUP; tail -n 0 -f '{}' </dev/null 2>/dev/null | exec '{}' >> '{}' 2>&1 & echo $! > '{}'",
        cin.to_string_lossy(),
        start_sh.to_string_lossy(),
        cout.to_string_lossy(),
        pid_file.to_string_lossy(),
    );

    let use_systemd = is_systemd_user_available().await && ensure_user_linger().await;
    let status = if use_systemd {
        let unit_name = format!("minepi-{}-{}", server.id, std::process::id());
        let service_cmd = format!("{}; wait", base_cmd);
        info!(
            "Launching server '{}' via systemd-run --user transient service (unit {})",
            server.name, unit_name
        );
        Command::new("systemd-run")
            .args([
                "--user",
                "--collect",
                "--unit",
                &unit_name,
                "sh",
                "-c",
                &service_cmd,
            ])
            .current_dir(&server.path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await?
    } else {
        info!(
            "Launching server '{}' via detached setsid session (SIGHUP-immune)",
            server.name
        );
        Command::new("setsid")
            .args(["-f", "sh", "-c", &base_cmd])
            .current_dir(&server.path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await?
    };

    if !status.success() {
        return Err(RunnerError::LaunchFailed(format!(
            "Launcher exited with status {:?}",
            status.code()
        )));
    }

    // Wait briefly for the shell to write the child PID
    for _ in 0..20 {
        if let Ok(content) = std::fs::read_to_string(&pid_file) {
            if let Ok(pid) = content.trim().parse::<u32>() {
                info!("Server '{}' started with PID {}", server.name, pid);
                return Ok(pid);
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    Err(RunnerError::PidNotRecorded)
}

/// Appends a console command (e.g. `say Hello`, `stop`, `list`) to the server's input stream.
pub fn send_console_command(server_dir: &Path, command: &str) -> Result<(), RunnerError> {
    let cin = console_in_path(server_dir);
    if let Some(parent) = cin.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut file = OpenOptions::new().create(true).append(true).open(&cin)?;
    writeln!(file, "{}", command.trim_end_matches(['\r', '\n']))?;
    file.flush()?;
    Ok(())
}

/// Gracefully stops a running server: sends `stop`, waits up to 15s, then sends SIGTERM / SIGKILL.
pub async fn stop_server_graceful(server: &ServerInstance) -> Result<(), RunnerError> {
    let Some(pid) = server.pid else {
        return Ok(());
    };

    let inspector = LinuxProcessInspector;
    if !inspector.is_pid_alive(pid) {
        return Ok(());
    }

    info!(
        "Sending 'stop' command to server '{}' (PID {})",
        server.name, pid
    );
    if let Err(e) = send_console_command(&server.path, "stop") {
        warn!("Failed to write 'stop' to console.in: {}", e);
    }

    // Wait up to 15 seconds for graceful Minecraft shutdown
    for _ in 0..60 {
        if !inspector.is_pid_alive(pid) {
            info!("Server '{}' (PID {}) stopped gracefully", server.name, pid);
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }

    warn!(
        "Server '{}' (PID {}) did not exit in 15s; sending SIGTERM",
        server.name, pid
    );
    let _ = Command::new("kill")
        .args(["-TERM", &pid.to_string()])
        .status()
        .await;

    for _ in 0..20 {
        if !inspector.is_pid_alive(pid) {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }

    warn!(
        "Server '{}' (PID {}) ignored SIGTERM; sending SIGKILL",
        server.name, pid
    );
    let _ = Command::new("kill")
        .args(["-KILL", &pid.to_string()])
        .status()
        .await;

    Ok(())
}

/// Reads the last `max_lines` from `<server_dir>/logs/latest.log`,
/// falling back to `.minepi/console.out` during early startup.
pub fn read_server_log_tail(server_dir: &Path, max_lines: usize) -> Vec<String> {
    let latest_log = server_dir.join("logs").join("latest.log");
    let console_out = console_out_path(server_dir);

    let target = if latest_log.is_file() {
        latest_log
    } else if console_out.is_file() {
        console_out
    } else {
        return vec!["Server log is empty. Start the server to view output.".to_string()];
    };

    let Ok(file) = std::fs::File::open(target) else {
        return vec!["Failed to open server log file.".to_string()];
    };

    let reader = BufReader::new(file);
    let mut lines: Vec<String> = reader.lines().map_while(Result::ok).collect();
    if lines.len() > max_lines {
        lines.drain(0..lines.len() - max_lines);
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_send_console_command_and_read_log_tail() {
        let tmp = std::env::temp_dir().join("minepi_runner_test");
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(tmp.join("logs")).expect("create logs dir");

        send_console_command(&tmp, "say hello").expect("send command");
        send_console_command(&tmp, "list").expect("send command");

        let cin_content = std::fs::read_to_string(console_in_path(&tmp)).expect("read console.in");
        assert_eq!(cin_content, "say hello\nlist\n");

        let log_file = tmp.join("logs/latest.log");
        let mut content = String::new();
        for i in 1..=25 {
            content.push_str(&format!(
                "[12:00:{:02}] [Server thread/INFO]: Line {}\n",
                i, i
            ));
        }
        std::fs::write(&log_file, content).expect("write log");

        let tail = read_server_log_tail(&tmp, 10);
        assert_eq!(tail.len(), 10);
        assert!(tail[0].contains("Line 16"));
        assert!(tail[9].contains("Line 25"));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
