use super::{
    BoxFuture, DependencyType, ModDependency, ModProvider, ModSummary, ModVersion, ProviderError,
    ProviderKind, SearchQuery, SideSupport,
};
use crate::hardware::LoaderKind;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use tracing::debug;

pub const CURSEFORGE_API_BASE: &str = "https://api.curseforge.com/v1";
const MINECRAFT_GAME_ID: u32 = 432;
const MODS_CLASS_ID: u32 = 6;

pub fn loader_to_curseforge_type(loader: LoaderKind) -> Option<u32> {
    match loader {
        LoaderKind::Forge => Some(1),
        LoaderKind::Fabric => Some(4),
        LoaderKind::Quilt => Some(5),
        LoaderKind::NeoForge => Some(6),
        LoaderKind::Paper | LoaderKind::Purpur | LoaderKind::Vanilla => None,
    }
}

#[derive(Debug, Deserialize)]
struct CfSearchResponse {
    data: Vec<CfMod>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CfMod {
    id: u64,
    slug: String,
    name: String,
    summary: String,
    download_count: u64,
    links: Option<CfLinks>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CfLinks {
    website_url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct CfFilesResponse {
    data: Vec<CfFile>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CfFile {
    id: u64,
    mod_id: u64,
    display_name: String,
    file_name: String,
    file_length: u64,
    download_url: Option<String>,
    is_available: Option<bool>,
    game_versions: Vec<String>,
    dependencies: Vec<CfDependency>,
    hashes: Option<Vec<CfHash>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CfDependency {
    mod_id: u64,
    relation_type: u32,
}

#[derive(Debug, Deserialize)]
struct CfHash {
    value: String,
    algo: u32, // 1 = Sha1, 2 = Md5
}

pub struct CurseForgeClient {
    client: reqwest::Client,
    api_key: Option<String>,
    base_url: String,
}

impl CurseForgeClient {
    pub fn new(client: reqwest::Client, api_key: Option<String>) -> Self {
        Self {
            client,
            api_key,
            base_url: CURSEFORGE_API_BASE.to_string(),
        }
    }

    fn require_key(&self) -> Result<&str, ProviderError> {
        self.api_key
            .as_deref()
            .filter(|k| !k.trim().is_empty())
            .ok_or_else(|| {
                ProviderError::MissingApiKey(
                    "CURSEFORGE_API_KEY is not set (env or config.toml). Use Modrinth instead."
                        .to_string(),
                )
            })
    }
}

impl ModProvider for CurseForgeClient {
    fn kind(&self) -> ProviderKind {
        ProviderKind::CurseForge
    }

    fn search(&self, query: &SearchQuery) -> BoxFuture<'_, Result<Vec<ModSummary>, ProviderError>> {
        let query_text = query.query.clone();
        let mc_version = query.mc_version.clone();
        let loader = query.loader;
        let limit = query.limit;
        let offset = query.offset;

        Box::pin(async move {
            let api_key = self.require_key()?.to_string();
            let url = format!("{}/mods/search", self.base_url);

            let mut params = vec![
                ("gameId", MINECRAFT_GAME_ID.to_string()),
                ("classId", MODS_CLASS_ID.to_string()),
                ("searchFilter", query_text),
                ("gameVersion", mc_version),
                ("pageSize", limit.to_string()),
                ("index", offset.to_string()),
                ("sortField", "2".to_string()), // Popularity
                ("sortOrder", "desc".to_string()),
            ];

            if let Some(loader_id) = loader_to_curseforge_type(loader) {
                params.push(("modLoaderType", loader_id.to_string()));
            }

            debug!("CurseForge search params: {:?}", params);

            let resp: CfSearchResponse = self
                .client
                .get(&url)
                .header("x-api-key", api_key)
                .query(&params)
                .send()
                .await?
                .error_for_status()?
                .json()
                .await?;

            Ok(resp
                .data
                .into_iter()
                .map(|m| {
                    let website = m.links.and_then(|l| l.website_url).unwrap_or_else(|| {
                        format!("https://www.curseforge.com/minecraft/mc-mods/{}", m.slug)
                    });

                    ModSummary {
                        id: m.id.to_string(),
                        slug: m.slug,
                        name: m.name,
                        summary: m.summary,
                        downloads: m.download_count,
                        provider: ProviderKind::CurseForge,
                        server_side: SideSupport::Unknown,
                        url: website,
                    }
                })
                .collect())
        })
    }

    fn get_versions(
        &self,
        project_id: &str,
        mc_version: &str,
        loader: LoaderKind,
    ) -> BoxFuture<'_, Result<Vec<ModVersion>, ProviderError>> {
        let project_id = project_id.to_string();
        let mc_version = mc_version.to_string();

        Box::pin(async move {
            let api_key = self.require_key()?.to_string();
            let url = format!("{}/mods/{}/files", self.base_url, project_id);

            let mut params = vec![("gameVersion", mc_version)];
            if let Some(loader_id) = loader_to_curseforge_type(loader) {
                params.push(("modLoaderType", loader_id.to_string()));
            }

            let resp: CfFilesResponse = self
                .client
                .get(&url)
                .header("x-api-key", api_key)
                .query(&params)
                .send()
                .await?
                .error_for_status()?
                .json()
                .await?;

            Ok(resp
                .data
                .into_iter()
                .map(|f| {
                    let sha1 = f
                        .hashes
                        .and_then(|hs| hs.into_iter().find(|h| h.algo == 1).map(|h| h.value));

                    // CurseForge relationType: 3 = RequiredDependency, 2 = OptionalDependency, 5 = Incompatible, 1 = EmbeddedLibrary
                    let deps = f
                        .dependencies
                        .into_iter()
                        .map(|d| {
                            let dtype = match d.relation_type {
                                3 => DependencyType::Required,
                                5 => DependencyType::Incompatible,
                                1 => DependencyType::Embedded,
                                _ => DependencyType::Optional,
                            };
                            ModDependency {
                                project_id: d.mod_id.to_string(),
                                version_id: None,
                                dependency_type: dtype,
                            }
                        })
                        .collect();

                    let download_url = if f.is_available == Some(false) {
                        None
                    } else {
                        f.download_url
                    };

                    ModVersion {
                        id: f.id.to_string(),
                        project_id: f.mod_id.to_string(),
                        name: f.display_name,
                        version_number: f.file_name.clone(),
                        mc_versions: f.game_versions,
                        loaders: vec![loader.as_str().to_string()],
                        download_url,
                        filename: f.file_name,
                        file_size: f.file_length,
                        sha1,
                        dependencies: deps,
                    }
                })
                .collect())
        })
    }

    fn download_file(
        &self,
        version: &ModVersion,
        dest_dir: &Path,
    ) -> BoxFuture<'_, Result<PathBuf, ProviderError>> {
        let url = version.download_url.clone();
        let filename = version.filename.clone();
        let mod_name = version.name.clone();
        let project_id = version.project_id.clone();
        let dest_dir = dest_dir.to_path_buf();

        Box::pin(async move {
            let Some(download_url) = url else {
                return Err(ProviderError::DistributionRestricted {
                    mod_name,
                    url: format!("https://www.curseforge.com/projects/{}", project_id),
                });
            };

            std::fs::create_dir_all(&dest_dir)?;

            let bytes = self
                .client
                .get(&download_url)
                .send()
                .await?
                .error_for_status()?
                .bytes()
                .await?;

            let dest_path = dest_dir.join(&filename);
            std::fs::write(&dest_path, &bytes)?;
            Ok(dest_path)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_curseforge_missing_api_key_does_not_panic() {
        let client = CurseForgeClient::new(reqwest::Client::new(), None);
        let query = SearchQuery {
            query: "lithium".to_string(),
            mc_version: "1.21.1".to_string(),
            loader: LoaderKind::Fabric,
            limit: 10,
            offset: 0,
        };
        let err = client
            .search(&query)
            .await
            .expect_err("Should return MissingApiKey");
        assert!(matches!(err, ProviderError::MissingApiKey(_)));
    }

    #[tokio::test]
    async fn test_curseforge_distribution_restricted_handled() {
        let client = CurseForgeClient::new(reqwest::Client::new(), Some("test-key".to_string()));
        let version = ModVersion {
            id: "123".to_string(),
            project_id: "456".to_string(),
            name: "Restricted Mod".to_string(),
            version_number: "1.0.0".to_string(),
            mc_versions: vec!["1.21.1".to_string()],
            loaders: vec!["Fabric".to_string()],
            download_url: None,
            filename: "restricted.jar".to_string(),
            file_size: 1024,
            sha1: None,
            dependencies: vec![],
        };

        let err = client
            .download_file(&version, Path::new("/tmp/minepi_cf_test"))
            .await
            .expect_err("Should fail with DistributionRestricted");
        assert!(matches!(err, ProviderError::DistributionRestricted { .. }));
    }

    #[test]
    fn test_curseforge_loader_mapping() {
        assert_eq!(loader_to_curseforge_type(LoaderKind::Forge), Some(1));
        assert_eq!(loader_to_curseforge_type(LoaderKind::Fabric), Some(4));
        assert_eq!(loader_to_curseforge_type(LoaderKind::Quilt), Some(5));
        assert_eq!(loader_to_curseforge_type(LoaderKind::NeoForge), Some(6));
        assert_eq!(loader_to_curseforge_type(LoaderKind::Paper), None);
    }
}
