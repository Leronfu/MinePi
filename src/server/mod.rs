//! Server lifecycle, persistent state, detached runner, and configuration tuning.

pub mod runner;
pub mod state;
pub mod tune;

pub use toml::Value as TomlValue;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ServerStatus {
    Running,
    Stopped,
    Starting,
    Stopping,
}

fn default_max_players() -> u32 {
    20
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ServerInstance {
    pub id: String,
    pub name: String,
    pub path: std::path::PathBuf,
    pub version: String,
    pub loader: String,
    pub port: u16,
    pub memory_mb: u32,
    #[serde(default = "default_max_players")]
    pub max_players: u32,
    pub pid: Option<u32>,
    pub status: ServerStatus,
}
