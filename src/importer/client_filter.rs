use super::prism::PrismModEntry;
use crate::providers::modrinth::{MINEPI_USER_AGENT, MODRINTH_API_BASE};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read};
use tracing::debug;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilterReason {
    JarMetadata(String),
    ModrinthUnsupported,
    KnownClientStoplist(String),
}

impl FilterReason {
    pub fn label(&self) -> String {
        match self {
            FilterReason::JarMetadata(detail) => format!("JAR meta: {}", detail),
            FilterReason::ModrinthUnsupported => "Modrinth: server_side=unsupported".to_string(),
            FilterReason::KnownClientStoplist(kw) => format!("Stoplist: {}", kw),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ModFilterItem {
    pub entry: PrismModEntry,
    pub included: bool,
    pub client_reason: Option<FilterReason>,
}

const CLIENT_MOD_STOPLIST: &[&str] = &[
    "sodium",
    "iris",
    "oculus",
    "rubidium",
    "embeddium",
    "optifine",
    "zoomify",
    "okzoomer",
    "ok-zoomer",
    "modmenu",
    "immediatelyfast",
    "entityculling",
    "cullleaves",
    "reeses_sodium_options",
    "reeses-sodium-options",
    "sodium-extra",
    "continuity",
    "lambdynamiclights",
    "replaymod",
    "litematica",
    "mousetweaks",
    "mouse_tweaks",
    "distanthorizons",
];

/// Checks if the mod filename matches the built-in stoplist of known client-only mods.
pub fn match_client_stoplist(filename: &str) -> Option<&'static str> {
    let lower = filename.to_lowercase();
    CLIENT_MOD_STOPLIST
        .iter()
        .copied()
        .find(|&kw| lower.contains(kw))
}

#[derive(Debug, Deserialize)]
struct FabricModJson {
    environment: Option<String>,
}

#[derive(Debug, Deserialize)]
struct QuiltModJson {
    quilt_loader: Option<QuiltLoaderSection>,
    environment: Option<String>,
}

#[derive(Debug, Deserialize)]
struct QuiltLoaderSection {
    environment: Option<String>,
}

/// Method 1: Inspects inner `.jar` metadata files to detect client-only mods.
pub fn inspect_jar_bytes(jar_bytes: &[u8]) -> Option<String> {
    let cursor = Cursor::new(jar_bytes);
    let mut archive = zip::ZipArchive::new(cursor).ok()?;

    // 1. Fabric: fabric.mod.json -> "environment": "client"
    if let Ok(mut f) = archive.by_name("fabric.mod.json") {
        let mut buf = String::new();
        if f.read_to_string(&mut buf).is_ok() {
            if let Ok(meta) = serde_json::from_str::<FabricModJson>(&buf) {
                if meta
                    .environment
                    .as_deref()
                    .is_some_and(|e| e.eq_ignore_ascii_case("client"))
                {
                    return Some("fabric.mod.json (environment=client)".to_string());
                }
            }
        }
    }

    // 2. Quilt: quilt.mod.json -> "environment": "client"
    if let Ok(mut f) = archive.by_name("quilt.mod.json") {
        let mut buf = String::new();
        if f.read_to_string(&mut buf).is_ok() {
            if let Ok(meta) = serde_json::from_str::<QuiltModJson>(&buf) {
                let env = meta
                    .quilt_loader
                    .and_then(|q| q.environment)
                    .or(meta.environment);
                if env
                    .as_deref()
                    .is_some_and(|e| e.eq_ignore_ascii_case("client"))
                {
                    return Some("quilt.mod.json (environment=client)".to_string());
                }
            }
        }
    }

    // 3. Forge / NeoForge: META-INF/mods.toml or META-INF/neoforge.mods.toml -> clientSideOnly=true
    for toml_path in ["META-INF/mods.toml", "META-INF/neoforge.mods.toml"] {
        if let Ok(mut f) = archive.by_name(toml_path) {
            let mut buf = String::new();
            if f.read_to_string(&mut buf).is_ok() {
                if let Ok(val) = toml::from_str::<toml::Value>(&buf) {
                    if val
                        .get("clientSideOnly")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false)
                    {
                        return Some(format!("{} (clientSideOnly=true)", toml_path));
                    }
                    if let Some(mods_arr) = val.get("mods").and_then(|v| v.as_array()) {
                        for m in mods_arr {
                            if m.get("clientSideOnly")
                                .and_then(|v| v.as_bool())
                                .unwrap_or(false)
                            {
                                return Some(format!("{} (clientSideOnly=true)", toml_path));
                            }
                        }
                    }
                }
            }
        }
    }

    None
}

#[derive(Debug, Serialize)]
struct VersionFilesRequest<'a> {
    hashes: &'a [String],
    algorithm: &'a str,
}

#[derive(Debug, Deserialize)]
struct VersionFileEntry {
    project_id: String,
}

#[derive(Debug, Deserialize)]
struct ProjectInfo {
    id: String,
    server_side: Option<String>,
}

/// Method 2: Queries Modrinth `POST /v2/version_files` + `GET /v2/projects` in batch
/// to identify which SHA-1 hashes belong to `server_side == "unsupported"` projects.
pub async fn fetch_modrinth_unsupported_hashes(
    client: &reqwest::Client,
    sha1_hashes: &[String],
) -> HashSet<String> {
    let mut unsupported = HashSet::new();
    if sha1_hashes.is_empty() {
        return unsupported;
    }

    let url = format!("{}/version_files", MODRINTH_API_BASE);
    let body = VersionFilesRequest {
        hashes: sha1_hashes,
        algorithm: "sha1",
    };

    let resp = match client
        .post(&url)
        .header(reqwest::header::USER_AGENT, MINEPI_USER_AGENT)
        .json(&body)
        .send()
        .await
    {
        Ok(r) if r.status().is_success() => r,
        Ok(r) => {
            debug!("Modrinth version_files returned status {}", r.status());
            return unsupported;
        }
        Err(e) => {
            debug!("Modrinth version_files request failed: {}", e);
            return unsupported;
        }
    };

    let hash_map: HashMap<String, VersionFileEntry> = match resp.json().await {
        Ok(m) => m,
        Err(_) => return unsupported,
    };

    if hash_map.is_empty() {
        return unsupported;
    }

    let project_ids: Vec<String> = hash_map
        .values()
        .map(|v| v.project_id.clone())
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();

    let ids_json = serde_json::to_string(&project_ids).unwrap_or_else(|_| "[]".to_string());
    let projects_url = format!("{}/projects", MODRINTH_API_BASE);

    let proj_resp = match client
        .get(&projects_url)
        .header(reqwest::header::USER_AGENT, MINEPI_USER_AGENT)
        .query(&[("ids", ids_json)])
        .send()
        .await
    {
        Ok(r) if r.status().is_success() => r,
        _ => return unsupported,
    };

    let projects: Vec<ProjectInfo> = match proj_resp.json().await {
        Ok(p) => p,
        Err(_) => return unsupported,
    };

    let unsupported_projects: HashSet<String> = projects
        .into_iter()
        .filter(|p| p.server_side.as_deref() == Some("unsupported"))
        .map(|p| p.id)
        .collect();

    for (hash, entry) in hash_map {
        if unsupported_projects.contains(&entry.project_id) {
            unsupported.insert(hash);
        }
    }

    unsupported
}

/// Applies all 3 client-mod detection methods to the list of mods found in a Prism archive.
pub fn filter_prism_mods(
    mods: Vec<PrismModEntry>,
    modrinth_unsupported_hashes: &HashSet<String>,
) -> Vec<ModFilterItem> {
    mods.into_iter()
        .map(|entry| {
            let reason = if let Some(meta_detail) = &entry.meta_client_only {
                Some(FilterReason::JarMetadata(meta_detail.clone()))
            } else if modrinth_unsupported_hashes.contains(&entry.sha1) {
                Some(FilterReason::ModrinthUnsupported)
            } else {
                match_client_stoplist(&entry.filename)
                    .map(|kw| FilterReason::KnownClientStoplist(kw.to_string()))
            };

            let included = reason.is_none();
            ModFilterItem {
                entry,
                included,
                client_reason: reason,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn build_mock_jar(entries: &[(&str, &str)]) -> Vec<u8> {
        let mut buf = Vec::new();
        {
            let mut zip = zip::ZipWriter::new(Cursor::new(&mut buf));
            let opts = zip::write::SimpleFileOptions::default();
            for (name, content) in entries {
                zip.start_file(*name, opts).expect("start_file");
                zip.write_all(content.as_bytes()).expect("write_all");
            }
            zip.finish().expect("finish");
        }
        buf
    }

    #[test]
    fn test_inspect_jar_fabric_client_only() {
        let jar = build_mock_jar(&[(
            "fabric.mod.json",
            r#"{"schemaVersion":1,"id":"sodium","environment":"client"}"#,
        )]);
        let reason = inspect_jar_bytes(&jar);
        assert!(reason.is_some());
        assert!(reason.expect("reason").contains("fabric.mod.json"));
    }

    #[test]
    fn test_inspect_jar_forge_client_side_only() {
        let jar = build_mock_jar(&[(
            "META-INF/mods.toml",
            "modLoader=\"javafml\"\nclientSideOnly=true\n[[mods]]\nmodId=\"oculus\"\n",
        )]);
        let reason = inspect_jar_bytes(&jar);
        assert!(reason.is_some());
        assert!(reason.expect("reason").contains("clientSideOnly=true"));
    }

    #[test]
    fn test_inspect_jar_server_compatible_returns_none() {
        let jar = build_mock_jar(&[(
            "fabric.mod.json",
            r#"{"schemaVersion":1,"id":"lithium","environment":"*"}"#,
        )]);
        assert!(inspect_jar_bytes(&jar).is_none());
    }

    #[test]
    fn test_filter_prism_mods_combines_all_three_methods() {
        let mods = vec![
            PrismModEntry {
                zip_path: "mods/custom-hud.jar".into(),
                filename: "custom-hud.jar".into(),
                sha1: "aaa".into(),
                size_bytes: 100,
                meta_client_only: Some("fabric.mod.json (environment=client)".into()),
            },
            PrismModEntry {
                zip_path: "mods/unknown-visual.jar".into(),
                filename: "unknown-visual.jar".into(),
                sha1: "hash_unsupported".into(),
                size_bytes: 100,
                meta_client_only: None,
            },
            PrismModEntry {
                zip_path: "mods/Iris-1.7.0.jar".into(),
                filename: "Iris-1.7.0.jar".into(),
                sha1: "ccc".into(),
                size_bytes: 100,
                meta_client_only: None,
            },
            PrismModEntry {
                zip_path: "mods/lithium-fabric.jar".into(),
                filename: "lithium-fabric.jar".into(),
                sha1: "ddd".into(),
                size_bytes: 100,
                meta_client_only: None,
            },
        ];

        let mut modrinth_bad = HashSet::new();
        modrinth_bad.insert("hash_unsupported".to_string());

        let filtered = filter_prism_mods(mods, &modrinth_bad);
        assert_eq!(filtered.len(), 4);
        assert!(!filtered[0].included); // JarMetadata
        assert!(!filtered[1].included); // ModrinthUnsupported
        assert!(!filtered[2].included); // Stoplist ("iris")
        assert!(filtered[3].included); // Lithium stays!
    }
}
