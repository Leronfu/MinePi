use super::{ServerInstance, ServerStatus};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use thiserror::Error;
use tracing::{debug, info};

#[derive(Debug, Error)]
pub enum StateError {
    #[error("I/O error accessing state file {path:?}: {source}")]
    Io { path: PathBuf, source: io::Error },

    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),
}

/// Loads persisted server instances from `~/.local/share/minepi/state.json`.
/// Returns an empty list if the state file does not exist yet.
pub fn load_state(state_file: &Path) -> Result<Vec<ServerInstance>, StateError> {
    if !state_file.exists() {
        return Ok(Vec::new());
    }
    let content = std::fs::read_to_string(state_file).map_err(|source| StateError::Io {
        path: state_file.to_path_buf(),
        source,
    })?;
    if content.trim().is_empty() {
        return Ok(Vec::new());
    }
    let servers: Vec<ServerInstance> = serde_json::from_str(&content)?;
    Ok(servers)
}

/// Atomically writes server state to `state_file` (write to temp file -> sync -> rename).
pub fn save_state_atomic(state_file: &Path, servers: &[ServerInstance]) -> Result<(), StateError> {
    if let Some(parent) = state_file.parent() {
        std::fs::create_dir_all(parent).map_err(|source| StateError::Io {
            path: parent.to_path_buf(),
            source,
        })?;
    }

    let tmp_path = state_file.with_extension("json.tmp");
    let json = serde_json::to_string_pretty(servers)?;

    {
        let mut file = std::fs::File::create(&tmp_path).map_err(|source| StateError::Io {
            path: tmp_path.clone(),
            source,
        })?;
        file.write_all(json.as_bytes())
            .map_err(|source| StateError::Io {
                path: tmp_path.clone(),
                source,
            })?;
        file.sync_all().map_err(|source| StateError::Io {
            path: tmp_path.clone(),
            source,
        })?;
    }

    std::fs::rename(&tmp_path, state_file).map_err(|source| StateError::Io {
        path: state_file.to_path_buf(),
        source,
    })?;

    debug!("Saved state atomically for {} server(s)", servers.len());
    Ok(())
}

/// Abstraction over OS process inspection (`/proc/<pid>`) for unit testing.
pub trait ProcessInspector {
    fn is_pid_alive(&self, pid: u32) -> bool;
    fn read_cmdline(&self, pid: u32) -> Option<String>;
}

pub struct LinuxProcessInspector;

impl ProcessInspector for LinuxProcessInspector {
    fn is_pid_alive(&self, pid: u32) -> bool {
        Path::new("/proc").join(pid.to_string()).exists()
    }

    fn read_cmdline(&self, pid: u32) -> Option<String> {
        let cmdline_path = Path::new("/proc").join(pid.to_string()).join("cmdline");
        let bytes = std::fs::read(cmdline_path).ok()?;
        if bytes.is_empty() {
            return None;
        }
        let text = bytes
            .into_iter()
            .map(|b| if b == 0 { b' ' } else { b })
            .collect::<Vec<u8>>();
        Some(String::from_utf8_lossy(&text).trim().to_string())
    }
}

/// Reconciles persisted server PIDs against live OS processes so `Running`/`Stopped`
/// status is accurate after SSH disconnects, MinePi restarts, or host reboots.
pub fn reconcile_server_states(servers: &mut [ServerInstance], inspector: &dyn ProcessInspector) {
    for srv in servers.iter_mut() {
        let Some(pid) = srv.pid else {
            srv.status = ServerStatus::Stopped;
            continue;
        };

        if !inspector.is_pid_alive(pid) {
            info!(
                "Server '{}' PID {} is no longer alive; marking Stopped",
                srv.name, pid
            );
            srv.pid = None;
            srv.status = ServerStatus::Stopped;
            continue;
        }

        let cmdline = inspector
            .read_cmdline(pid)
            .unwrap_or_default()
            .to_lowercase();
        let path_str = srv.path.to_string_lossy().to_lowercase();
        let matches_java = cmdline.contains("java");
        let matches_server = cmdline.contains(&path_str)
            || cmdline.contains(&srv.id.to_lowercase())
            || cmdline.contains("nogui");

        if matches_java && matches_server {
            srv.status = ServerStatus::Running;
        } else {
            info!(
                "PID {} cmdline does not match server '{}'; marking Stopped",
                pid, srv.name
            );
            srv.pid = None;
            srv.status = ServerStatus::Stopped;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    struct MockInspector {
        processes: HashMap<u32, String>,
    }

    impl ProcessInspector for MockInspector {
        fn is_pid_alive(&self, pid: u32) -> bool {
            self.processes.contains_key(&pid)
        }

        fn read_cmdline(&self, pid: u32) -> Option<String> {
            self.processes.get(&pid).cloned()
        }
    }

    #[test]
    fn test_atomic_save_and_load_state() {
        let tmp = std::env::temp_dir().join("minepi_state_test");
        let _ = std::fs::remove_dir_all(&tmp);
        let state_file = tmp.join("state.json");

        let servers = vec![ServerInstance {
            id: "srv-1".into(),
            name: "survival".into(),
            path: tmp.join("servers/survival"),
            version: "1.21.4".into(),
            loader: "Purpur".into(),
            port: 25565,
            memory_mb: 2048,
            max_players: 20,
            pid: Some(12345),
            status: ServerStatus::Running,
        }];

        save_state_atomic(&state_file, &servers).expect("save state");
        assert!(state_file.is_file());
        assert!(!state_file.with_extension("json.tmp").exists());

        let loaded = load_state(&state_file).expect("load state");
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].name, "survival");
        assert_eq!(loaded[0].pid, Some(12345));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_reconcile_server_states() {
        let mut servers = vec![
            ServerInstance {
                id: "srv-1".into(),
                name: "alive-srv".into(),
                path: PathBuf::from("/home/pi/.local/share/minepi/servers/alive-srv"),
                version: "1.21.4".into(),
                loader: "Purpur".into(),
                port: 25565,
                memory_mb: 2048,
                max_players: 20,
                pid: Some(1001),
                status: ServerStatus::Stopped,
            },
            ServerInstance {
                id: "srv-2".into(),
                name: "dead-srv".into(),
                path: PathBuf::from("/home/pi/.local/share/minepi/servers/dead-srv"),
                version: "1.21.1".into(),
                loader: "Fabric".into(),
                port: 25566,
                memory_mb: 2048,
                max_players: 20,
                pid: Some(2002),
                status: ServerStatus::Running,
            },
            ServerInstance {
                id: "srv-3".into(),
                name: "reused-pid-srv".into(),
                path: PathBuf::from("/home/pi/.local/share/minepi/servers/reused"),
                version: "1.21.1".into(),
                loader: "Paper".into(),
                port: 25567,
                memory_mb: 2048,
                max_players: 20,
                pid: Some(3003),
                status: ServerStatus::Running,
            },
        ];

        let mut procs = HashMap::new();
        procs.insert(
            1001,
            "/usr/bin/java -Xmx2048M -Dminepi.id=srv-1 -jar purpur.jar nogui".to_string(),
        );
        procs.insert(3003, "/usr/bin/python3 some_other_process.py".to_string());

        let inspector = MockInspector { processes: procs };
        reconcile_server_states(&mut servers, &inspector);

        assert_eq!(servers[0].status, ServerStatus::Running);
        assert_eq!(servers[0].pid, Some(1001));

        assert_eq!(servers[1].status, ServerStatus::Stopped);
        assert_eq!(servers[1].pid, None);

        assert_eq!(servers[2].status, ServerStatus::Stopped);
        assert_eq!(servers[2].pid, None);
    }
}
