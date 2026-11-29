//! Mod and plugin providers (Modrinth API v2, CurseForge API v1).

pub mod curseforge;
pub mod modrinth;

use crate::hardware::LoaderKind;
use serde::{Deserialize, Serialize};
use std::collections::{HashSet, VecDeque};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use thiserror::Error;
use tracing::{info, warn};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

#[derive(Debug, Error)]
pub enum ProviderError {
    #[error("HTTP request error: {0}")]
    Http(#[from] reqwest::Error),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("CurseForge API key not configured: {0}")]
    MissingApiKey(String),

    #[error("Author restricted direct download for '{mod_name}'. Download manually at: {url}")]
    DistributionRestricted { mod_name: String, url: String },

    #[error("Project or version not found: {0}")]
    NotFound(String),

    #[error("Invalid API response: {0}")]
    InvalidResponse(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProviderKind {
    Modrinth,
    CurseForge,
}

impl ProviderKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            ProviderKind::Modrinth => "Modrinth",
            ProviderKind::CurseForge => "CurseForge",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SideSupport {
    Required,
    Optional,
    Unsupported,
    Unknown,
}

impl SideSupport {
    pub fn as_str(&self) -> &'static str {
        match self {
            SideSupport::Required => "required",
            SideSupport::Optional => "optional",
            SideSupport::Unsupported => "unsupported",
            SideSupport::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DependencyType {
    Required,
    Optional,
    Incompatible,
    Embedded,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModDependency {
    pub project_id: String,
    pub version_id: Option<String>,
    pub dependency_type: DependencyType,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModSummary {
    pub id: String,
    pub slug: String,
    pub name: String,
    pub summary: String,
    pub downloads: u64,
    pub provider: ProviderKind,
    pub server_side: SideSupport,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModVersion {
    pub id: String,
    pub project_id: String,
    pub name: String,
    pub version_number: String,
    pub mc_versions: Vec<String>,
    pub loaders: Vec<String>,
    pub download_url: Option<String>,
    pub filename: String,
    pub file_size: u64,
    pub sha1: Option<String>,
    pub dependencies: Vec<ModDependency>,
}

#[derive(Debug, Clone)]
pub struct SearchQuery {
    pub query: String,
    pub mc_version: String,
    pub loader: LoaderKind,
    pub limit: u32,
    pub offset: u32,
}

/// Unified asynchronous trait for mod/plugin repositories.
pub trait ModProvider: Send + Sync {
    fn kind(&self) -> ProviderKind;

    fn search(&self, query: &SearchQuery) -> BoxFuture<'_, Result<Vec<ModSummary>, ProviderError>>;

    fn get_versions(
        &self,
        project_id: &str,
        mc_version: &str,
        loader: LoaderKind,
    ) -> BoxFuture<'_, Result<Vec<ModVersion>, ProviderError>>;

    fn download_file(
        &self,
        version: &ModVersion,
        dest_dir: &Path,
    ) -> BoxFuture<'_, Result<PathBuf, ProviderError>>;
}

/// Returns `"plugins"` for Bukkit/Spigot/Paper/Purpur servers, `"mods"` for modded loaders.
pub fn target_mods_subdir(loader: LoaderKind) -> &'static str {
    match loader {
        LoaderKind::Paper | LoaderKind::Purpur => "plugins",
        LoaderKind::Fabric
        | LoaderKind::Quilt
        | LoaderKind::NeoForge
        | LoaderKind::Forge
        | LoaderKind::Vanilla => "mods",
    }
}

#[derive(Debug, Clone, Default)]
pub struct DownloadBatchResult {
    pub downloaded_files: Vec<PathBuf>,
    pub warnings: Vec<String>,
}

/// Resolves required dependencies recursively and downloads all mod/plugin files into `dest_dir`.
pub async fn resolve_and_download_mods(
    provider: &dyn ModProvider,
    selected_mods: &[ModSummary],
    mc_version: &str,
    loader: LoaderKind,
    dest_dir: &Path,
) -> Result<DownloadBatchResult, ProviderError> {
    std::fs::create_dir_all(dest_dir)?;

    let mut result = DownloadBatchResult::default();
    let mut visited: HashSet<String> = HashSet::new();
    let mut queue: VecDeque<(String, String)> = VecDeque::new();

    for m in selected_mods {
        if visited.insert(m.id.clone()) {
            queue.push_back((m.id.clone(), m.name.clone()));
        }
    }

    while let Some((project_id, project_name)) = queue.pop_front() {
        let versions = match provider.get_versions(&project_id, mc_version, loader).await {
            Ok(v) => v,
            Err(e) => {
                warn!("Failed to fetch versions for {}: {}", project_name, e);
                result.warnings.push(format!(
                    "Failed to fetch versions for '{}': {}",
                    project_name, e
                ));
                continue;
            }
        };

        let Some(latest) = versions.first() else {
            result.warnings.push(format!(
                "No compatible version of '{}' found for {} ({}).",
                project_name,
                mc_version,
                loader.as_str()
            ));
            continue;
        };

        for dep in &latest.dependencies {
            if dep.dependency_type == DependencyType::Required
                && visited.insert(dep.project_id.clone())
            {
                queue.push_back((dep.project_id.clone(), dep.project_id.clone()));
            }
        }

        match provider.download_file(latest, dest_dir).await {
            Ok(path) => {
                info!("Downloaded mod/plugin to {:?}", path);
                result.downloaded_files.push(path);
            }
            Err(ProviderError::DistributionRestricted { mod_name, url }) => {
                result.warnings.push(format!(
                    "Author of '{}' disabled direct downloads. Download manually at: {}",
                    mod_name, url
                ));
            }
            Err(e) => {
                result
                    .warnings
                    .push(format!("Failed to download '{}': {}", project_name, e));
            }
        }
    }

    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MockModProvider;

    impl ModProvider for MockModProvider {
        fn kind(&self) -> ProviderKind {
            ProviderKind::Modrinth
        }

        fn search(
            &self,
            _query: &SearchQuery,
        ) -> BoxFuture<'_, Result<Vec<ModSummary>, ProviderError>> {
            Box::pin(async { Ok(vec![]) })
        }

        fn get_versions(
            &self,
            project_id: &str,
            _mc_version: &str,
            _loader: LoaderKind,
        ) -> BoxFuture<'_, Result<Vec<ModVersion>, ProviderError>> {
            let pid = project_id.to_string();
            Box::pin(async move {
                if pid == "mod-a" {
                    Ok(vec![ModVersion {
                        id: "v-a".into(),
                        project_id: "mod-a".into(),
                        name: "Mod A".into(),
                        version_number: "1.0.0".into(),
                        mc_versions: vec!["1.21.1".into()],
                        loaders: vec!["fabric".into()],
                        download_url: Some("https://example.com/mod-a.jar".into()),
                        filename: "mod-a.jar".into(),
                        file_size: 10,
                        sha1: None,
                        dependencies: vec![ModDependency {
                            project_id: "fabric-api".into(),
                            version_id: None,
                            dependency_type: DependencyType::Required,
                        }],
                    }])
                } else if pid == "fabric-api" {
                    Ok(vec![ModVersion {
                        id: "v-fapi".into(),
                        project_id: "fabric-api".into(),
                        name: "Fabric API".into(),
                        version_number: "0.100.0".into(),
                        mc_versions: vec!["1.21.1".into()],
                        loaders: vec!["fabric".into()],
                        download_url: Some("https://example.com/fabric-api.jar".into()),
                        filename: "fabric-api.jar".into(),
                        file_size: 20,
                        sha1: None,
                        dependencies: vec![],
                    }])
                } else {
                    Ok(vec![])
                }
            })
        }

        fn download_file(
            &self,
            version: &ModVersion,
            dest_dir: &Path,
        ) -> BoxFuture<'_, Result<PathBuf, ProviderError>> {
            let path = dest_dir.join(&version.filename);
            Box::pin(async move {
                std::fs::write(&path, b"mock-jar")?;
                Ok(path)
            })
        }
    }

    #[tokio::test]
    async fn test_resolve_and_download_mods_pulls_required_dependencies() {
        let tmp = std::env::temp_dir().join("minepi_provider_dep_test");
        let _ = std::fs::remove_dir_all(&tmp);

        let selected = vec![ModSummary {
            id: "mod-a".into(),
            slug: "mod-a".into(),
            name: "Mod A".into(),
            summary: "Test mod".into(),
            downloads: 100,
            provider: ProviderKind::Modrinth,
            server_side: SideSupport::Required,
            url: "https://modrinth.com/mod/mod-a".into(),
        }];

        let res = resolve_and_download_mods(
            &MockModProvider,
            &selected,
            "1.21.1",
            LoaderKind::Fabric,
            &tmp,
        )
        .await
        .expect("Should resolve and download");

        assert!(res.warnings.is_empty());
        assert_eq!(res.downloaded_files.len(), 2);
        assert!(tmp.join("mod-a.jar").is_file());
        assert!(tmp.join("fabric-api.jar").is_file());
        assert_eq!(target_mods_subdir(LoaderKind::Paper), "plugins");
        assert_eq!(target_mods_subdir(LoaderKind::Fabric), "mods");

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
