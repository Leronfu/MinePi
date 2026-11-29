use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Global MinePi configuration stored in `~/.config/minepi/config.toml`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AppConfig {
    pub curseforge_api_key: Option<String>,
}

impl AppConfig {
    pub fn load_or_default(paths: &AppPaths) -> Self {
        let cfg_path = paths.config_file();
        if let Ok(content) = std::fs::read_to_string(&cfg_path) {
            if let Ok(parsed) = toml::from_str::<Self>(&content) {
                return parsed;
            }
        }
        Self::default()
    }

    pub fn resolve_curseforge_api_key(&self) -> Option<String> {
        if let Ok(env_key) = std::env::var("CURSEFORGE_API_KEY") {
            let trimmed = env_key.trim().to_string();
            if !trimmed.is_empty() {
                return Some(trimmed);
            }
        }
        self.curseforge_api_key
            .as_ref()
            .map(|k| k.trim().to_string())
            .filter(|k| !k.is_empty())
    }
}

/// Application path resolver following XDG standards on Linux
#[derive(Debug, Clone)]
pub struct AppPaths {
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub config_dir: PathBuf,
}

impl AppPaths {
    pub fn new() -> Result<Self> {
        let home = dirs::home_dir().context("Failed to resolve user home directory")?;

        let data_dir = dirs::data_dir()
            .unwrap_or_else(|| home.join(".local").join("share"))
            .join("minepi");

        let cache_dir = dirs::cache_dir()
            .unwrap_or_else(|| home.join(".cache"))
            .join("minepi");

        let config_dir = dirs::config_dir()
            .unwrap_or_else(|| home.join(".config"))
            .join("minepi");

        Ok(Self {
            data_dir,
            cache_dir,
            config_dir,
        })
    }

    pub fn logs_dir(&self) -> PathBuf {
        self.data_dir.join("logs")
    }

    pub fn servers_dir(&self) -> PathBuf {
        self.data_dir.join("servers")
    }

    pub fn tools_cache_dir(&self) -> PathBuf {
        self.cache_dir.join("tools")
    }

    pub fn state_file(&self) -> PathBuf {
        self.data_dir.join("state.json")
    }

    pub fn config_file(&self) -> PathBuf {
        self.config_dir.join("config.toml")
    }

    pub fn ensure_directories(&self) -> Result<()> {
        std::fs::create_dir_all(&self.data_dir)
            .with_context(|| format!("Failed to create data directory: {:?}", self.data_dir))?;
        std::fs::create_dir_all(self.logs_dir())
            .with_context(|| format!("Failed to create logs directory: {:?}", self.logs_dir()))?;
        std::fs::create_dir_all(self.servers_dir()).with_context(|| {
            format!(
                "Failed to create servers directory: {:?}",
                self.servers_dir()
            )
        })?;
        std::fs::create_dir_all(self.tools_cache_dir()).with_context(|| {
            format!(
                "Failed to create tools cache directory: {:?}",
                self.tools_cache_dir()
            )
        })?;
        std::fs::create_dir_all(&self.config_dir)
            .with_context(|| format!("Failed to create config directory: {:?}", self.config_dir))?;

        Ok(())
    }
}
