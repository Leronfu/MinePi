use super::{
    BoxFuture, DependencyType, ModDependency, ModProvider, ModSummary, ModVersion, ProviderError,
    ProviderKind, SearchQuery, SideSupport,
};
use crate::hardware::LoaderKind;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use tracing::debug;

pub const MODRINTH_API_BASE: &str = "https://api.modrinth.com/v2";
pub const MINEPI_USER_AGENT: &str = "MinePi/0.1.0 (github.com/Leronfu/MinePi)";

pub fn loader_to_modrinth_slug(loader: LoaderKind) -> &'static str {
    match loader {
        LoaderKind::Paper => "paper",
        LoaderKind::Purpur => "purpur",
        LoaderKind::Fabric => "fabric",
        LoaderKind::Quilt => "quilt",
        LoaderKind::NeoForge => "neoforge",
        LoaderKind::Forge => "forge",
        LoaderKind::Vanilla => "minecraft",
    }
}

/// Builds Modrinth `facets` JSON query string filtering by MC version, loader, and server support.
pub fn build_search_facets(mc_version: &str, loader: LoaderKind) -> String {
    let loader_facet = match loader {
        LoaderKind::Purpur => vec![
            "categories:purpur".to_string(),
            "categories:paper".to_string(),
        ],
        _ => vec![format!("categories:{}", loader_to_modrinth_slug(loader))],
    };
    let facets = serde_json::json!([
        [format!("versions:{}", mc_version)],
        loader_facet,
        ["server_side:required", "server_side:optional"]
    ]);
    facets.to_string()
}

/// Returns curated SBC optimization mod/plugin slugs for a given loader.
pub fn sbc_performance_pack_slugs(loader: LoaderKind) -> Vec<&'static str> {
    match loader {
        LoaderKind::Fabric | LoaderKind::Quilt => {
            vec![
                "lithium",
                "ferrite-core",
                "krypton",
                "modernfix",
                "c2me-fabric",
            ]
        }
        LoaderKind::NeoForge | LoaderKind::Forge => {
            vec!["ferrite-core", "modernfix"]
        }
        LoaderKind::Paper | LoaderKind::Purpur => {
            vec!["spark", "chunky"]
        }
        LoaderKind::Vanilla => vec![],
    }
}

fn parse_side_support(s: Option<&str>) -> SideSupport {
    match s {
        Some("required") => SideSupport::Required,
        Some("optional") => SideSupport::Optional,
        Some("unsupported") => SideSupport::Unsupported,
        _ => SideSupport::Unknown,
    }
}

#[derive(Debug, Deserialize)]
struct ModrinthSearchResponse {
    hits: Vec<ModrinthSearchHit>,
}

#[derive(Debug, Deserialize)]
struct ModrinthSearchHit {
    project_id: String,
    slug: String,
    title: String,
    description: String,
    downloads: u64,
    server_side: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ModrinthProject {
    id: String,
    slug: String,
    title: String,
    description: String,
    downloads: u64,
    server_side: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ModrinthVersionResponse {
    id: String,
    project_id: String,
    name: String,
    version_number: String,
    game_versions: Vec<String>,
    loaders: Vec<String>,
    files: Vec<ModrinthFile>,
    dependencies: Vec<ModrinthDependency>,
}

#[derive(Debug, Deserialize)]
struct ModrinthFile {
    url: String,
    filename: String,
    primary: bool,
    size: u64,
    hashes: ModrinthHashes,
}

#[derive(Debug, Deserialize)]
struct ModrinthHashes {
    sha1: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ModrinthDependency {
    project_id: Option<String>,
    version_id: Option<String>,
    dependency_type: String,
}

pub struct ModrinthClient {
    client: reqwest::Client,
    base_url: String,
}

impl ModrinthClient {
    pub fn new(client: reqwest::Client) -> Self {
        Self {
            client,
            base_url: MODRINTH_API_BASE.to_string(),
        }
    }

    pub fn with_base_url(client: reqwest::Client, base_url: impl Into<String>) -> Self {
        Self {
            client,
            base_url: base_url.into(),
        }
    }

    /// Fetches compatible SBC optimization mods/plugins for the selected MC version and loader.
    pub async fn fetch_sbc_performance_pack(
        &self,
        mc_version: &str,
        loader: LoaderKind,
    ) -> Result<Vec<ModSummary>, ProviderError> {
        let slugs = sbc_performance_pack_slugs(loader);
        let mut results = Vec::new();

        for slug in slugs {
            let versions = self.get_versions(slug, mc_version, loader).await;
            let Ok(v_list) = versions else {
                continue;
            };
            if v_list.is_empty() {
                continue;
            }

            let proj_url = format!("{}/project/{}", self.base_url, slug);
            let resp = self
                .client
                .get(&proj_url)
                .header(reqwest::header::USER_AGENT, MINEPI_USER_AGENT)
                .send()
                .await?;

            if !resp.status().is_success() {
                continue;
            }

            let proj: ModrinthProject = resp.json().await?;
            let side = parse_side_support(proj.server_side.as_deref());
            if side == SideSupport::Unsupported {
                continue;
            }

            results.push(ModSummary {
                id: proj.id,
                slug: proj.slug.clone(),
                name: proj.title,
                summary: proj.description,
                downloads: proj.downloads,
                provider: ProviderKind::Modrinth,
                server_side: side,
                url: format!("https://modrinth.com/mod/{}", proj.slug),
            });
        }

        Ok(results)
    }
}

impl ModProvider for ModrinthClient {
    fn kind(&self) -> ProviderKind {
        ProviderKind::Modrinth
    }

    fn search(&self, query: &SearchQuery) -> BoxFuture<'_, Result<Vec<ModSummary>, ProviderError>> {
        let query_text = query.query.clone();
        let mc_version = query.mc_version.clone();
        let loader = query.loader;
        let limit = query.limit;
        let offset = query.offset;

        Box::pin(async move {
            let facets = build_search_facets(&mc_version, loader);
            let url = format!("{}/search", self.base_url);

            debug!("Modrinth search: q='{}', facets={}", query_text, facets);

            let resp: ModrinthSearchResponse = self
                .client
                .get(&url)
                .header(reqwest::header::USER_AGENT, MINEPI_USER_AGENT)
                .query(&[
                    ("query", query_text),
                    ("facets", facets),
                    ("limit", limit.to_string()),
                    ("offset", offset.to_string()),
                ])
                .send()
                .await?
                .error_for_status()?
                .json()
                .await?;

            Ok(resp
                .hits
                .into_iter()
                .map(|h| {
                    let side = parse_side_support(h.server_side.as_deref());
                    let slug = h.slug.clone();
                    ModSummary {
                        id: h.project_id,
                        slug: h.slug,
                        name: h.title,
                        summary: h.description,
                        downloads: h.downloads,
                        provider: ProviderKind::Modrinth,
                        server_side: side,
                        url: format!("https://modrinth.com/mod/{}", slug),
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
            let loader_slug = loader_to_modrinth_slug(loader);
            let loaders_json = serde_json::json!([loader_slug]).to_string();
            let game_versions_json = serde_json::json!([mc_version]).to_string();
            let url = format!("{}/project/{}/version", self.base_url, project_id);

            let resp = self
                .client
                .get(&url)
                .header(reqwest::header::USER_AGENT, MINEPI_USER_AGENT)
                .query(&[
                    ("loaders", loaders_json),
                    ("game_versions", game_versions_json),
                ])
                .send()
                .await?;

            if resp.status() == reqwest::StatusCode::NOT_FOUND {
                return Err(ProviderError::NotFound(project_id));
            }

            let versions: Vec<ModrinthVersionResponse> = resp.error_for_status()?.json().await?;

            Ok(versions
                .into_iter()
                .filter_map(|v| {
                    let primary_file = v
                        .files
                        .iter()
                        .find(|f| f.primary)
                        .or_else(|| v.files.first())?;

                    let deps = v
                        .dependencies
                        .into_iter()
                        .filter_map(|d| {
                            let pid = d.project_id?;
                            let dtype = match d.dependency_type.as_str() {
                                "required" => DependencyType::Required,
                                "optional" => DependencyType::Optional,
                                "incompatible" => DependencyType::Incompatible,
                                "embedded" => DependencyType::Embedded,
                                _ => DependencyType::Optional,
                            };
                            Some(ModDependency {
                                project_id: pid,
                                version_id: d.version_id,
                                dependency_type: dtype,
                            })
                        })
                        .collect();

                    Some(ModVersion {
                        id: v.id,
                        project_id: v.project_id,
                        name: v.name,
                        version_number: v.version_number,
                        mc_versions: v.game_versions,
                        loaders: v.loaders,
                        download_url: Some(primary_file.url.clone()),
                        filename: primary_file.filename.clone(),
                        file_size: primary_file.size,
                        sha1: primary_file.hashes.sha1.clone(),
                        dependencies: deps,
                    })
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
        let dest_dir = dest_dir.to_path_buf();

        Box::pin(async move {
            let download_url = url.ok_or_else(|| ProviderError::NotFound(mod_name))?;
            std::fs::create_dir_all(&dest_dir)?;

            let bytes = self
                .client
                .get(&download_url)
                .header(reqwest::header::USER_AGENT, MINEPI_USER_AGENT)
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

    #[test]
    fn test_build_search_facets() {
        let facets = build_search_facets("1.21.4", LoaderKind::Fabric);
        assert!(facets.contains("versions:1.21.4"));
        assert!(facets.contains("categories:fabric"));
        assert!(facets.contains("server_side:required"));
        assert!(facets.contains("server_side:optional"));
    }

    #[test]
    fn test_sbc_performance_pack_slugs() {
        let fabric = sbc_performance_pack_slugs(LoaderKind::Fabric);
        assert!(fabric.contains(&"lithium"));
        assert!(fabric.contains(&"ferrite-core"));
        assert!(fabric.contains(&"krypton"));

        let paper = sbc_performance_pack_slugs(LoaderKind::Paper);
        assert!(paper.contains(&"spark"));
    }

    #[test]
    fn test_parse_modrinth_search_json() {
        let json = r#"{
            "hits": [
                {
                    "project_id": "gvQqBUqZ",
                    "slug": "lithium",
                    "title": "Lithium",
                    "description": "No-compromise game logic optimization mod",
                    "downloads": 15000000,
                    "server_side": "required"
                }
            ]
        }"#;

        let parsed: ModrinthSearchResponse =
            serde_json::from_str(json).expect("Valid Modrinth JSON");
        assert_eq!(parsed.hits.len(), 1);
        assert_eq!(parsed.hits[0].slug, "lithium");
        assert_eq!(
            parse_side_support(parsed.hits[0].server_side.as_deref()),
            SideSupport::Required
        );
    }
}
