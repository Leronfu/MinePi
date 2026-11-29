use super::client_filter::inspect_jar_bytes;
use crate::hardware::LoaderKind;
use serde::Deserialize;
use sha1::{Digest, Sha1};
use std::collections::HashSet;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ImporterError {
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),

    #[error("ZIP archive error: {0}")]
    Zip(#[from] zip::result::ZipError),

    #[error("JSON parse error in mmc-pack.json: {0}")]
    Json(#[from] serde_json::Error),

    #[error("Missing mmc-pack.json inside Prism Launcher archive")]
    MissingMmcPack,

    #[error("Could not determine Minecraft version from mmc-pack.json")]
    MissingMinecraftVersion,
}

#[derive(Debug, Clone)]
pub struct PrismModEntry {
    pub zip_path: String,
    pub filename: String,
    pub sha1: String,
    pub size_bytes: u64,
    pub meta_client_only: Option<String>,
}

#[derive(Debug, Clone)]
pub struct PrismArchiveAnalysis {
    pub instance_name: String,
    pub mc_version: String,
    pub loader: LoaderKind,
    pub loader_version: Option<String>,
    pub mods: Vec<PrismModEntry>,
    pub extra_dirs_found: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct MmcPack {
    components: Vec<MmcComponent>,
}

#[derive(Debug, Deserialize)]
struct MmcComponent {
    uid: String,
    version: Option<String>,
}

/// Parses `instance.cfg` to extract the human-readable instance `name=...`.
pub fn parse_instance_cfg(content: &str) -> Option<String> {
    for line in content.lines() {
        let trimmed = line.trim();
        if let Some(val) = trimmed.strip_prefix("name=") {
            let cleaned = val.trim().trim_matches('"');
            if !cleaned.is_empty() {
                return Some(cleaned.to_string());
            }
        }
    }
    None
}

/// Parses `mmc-pack.json` to extract Minecraft version and mod loader.
pub fn parse_mmc_pack_json(
    content: &str,
) -> Result<(String, LoaderKind, Option<String>), ImporterError> {
    let pack: MmcPack = serde_json::from_str(content)?;
    let mut mc_version: Option<String> = None;
    let mut loader = LoaderKind::Vanilla;
    let mut loader_version: Option<String> = None;

    for comp in pack.components {
        match comp.uid.as_str() {
            "net.minecraft" => {
                mc_version = comp.version;
            }
            "net.fabricmc.fabric-loader" => {
                loader = LoaderKind::Fabric;
                loader_version = comp.version;
            }
            "org.quiltmc.quilt-loader" => {
                loader = LoaderKind::Quilt;
                loader_version = comp.version;
            }
            "net.minecraftforge" => {
                loader = LoaderKind::Forge;
                loader_version = comp.version;
            }
            "net.neoforged" => {
                loader = LoaderKind::NeoForge;
                loader_version = comp.version;
            }
            _ => {}
        }
    }

    let mc = mc_version.ok_or(ImporterError::MissingMinecraftVersion)?;
    Ok((mc, loader, loader_version))
}

/// Normalizes a zip entry path to see if it belongs to `mods/`, `config/`, `defaultconfigs/`, `kubejs/`, etc.
/// Handles root layouts (`mods/foo.jar`), `minecraft/mods/foo.jar`, `.minecraft/mods/foo.jar`, or `<folder>/minecraft/mods/foo.jar`.
fn relative_instance_subpath(zip_path: &str) -> Option<&str> {
    let normalized = zip_path.trim_start_matches('/');
    const TARGET_ROOTS: [&str; 5] = ["mods/", "config/", "defaultconfigs/", "kubejs/", "scripts/"];

    for root in TARGET_ROOTS {
        if normalized.starts_with(root) {
            return Some(normalized);
        }
        if let Some(pos) = normalized.find(&format!("/{}", root)) {
            return Some(&normalized[pos + 1..]);
        }
    }
    None
}

fn sha1_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha1::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{:02x}", b);
    }
    hex
}

/// Inspects a Prism Launcher `.zip` archive without extracting it to disk.
pub fn inspect_prism_zip(zip_path: &Path) -> Result<PrismArchiveAnalysis, ImporterError> {
    let file = std::fs::File::open(zip_path)?;
    let mut archive = zip::ZipArchive::new(file)?;

    let mut instance_cfg_content: Option<String> = None;
    let mut mmc_pack_content: Option<String> = None;
    let mut mods = Vec::new();
    let mut extra_dirs = HashSet::new();

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        if entry.is_dir() {
            continue;
        }
        let name = entry.name().replace('\\', "/");

        if name == "instance.cfg" || name.ends_with("/instance.cfg") {
            let mut buf = String::new();
            if entry.read_to_string(&mut buf).is_ok() {
                instance_cfg_content = Some(buf);
            }
            continue;
        }

        if name == "mmc-pack.json" || name.ends_with("/mmc-pack.json") {
            let mut buf = String::new();
            if entry.read_to_string(&mut buf).is_ok() {
                mmc_pack_content = Some(buf);
            }
            continue;
        }

        if let Some(rel) = relative_instance_subpath(&name) {
            if let Some(mod_file) = rel.strip_prefix("mods/") {
                if mod_file.ends_with(".jar") && !mod_file.contains('/') {
                    let filename = mod_file.to_string();
                    let mut jar_bytes = Vec::with_capacity(entry.size() as usize);
                    entry.read_to_end(&mut jar_bytes)?;
                    let sha1 = sha1_hex(&jar_bytes);
                    let meta_client_only = inspect_jar_bytes(&jar_bytes);
                    mods.push(PrismModEntry {
                        zip_path: name,
                        filename,
                        sha1,
                        size_bytes: jar_bytes.len() as u64,
                        meta_client_only,
                    });
                }
            } else if let Some((top_dir, _)) = rel.split_once('/') {
                extra_dirs.insert(top_dir.to_string());
            }
        }
    }

    let mmc_raw = mmc_pack_content.ok_or(ImporterError::MissingMmcPack)?;
    let (mc_version, loader, loader_version) = parse_mmc_pack_json(&mmc_raw)?;

    let fallback_name = zip_path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "prism-server".to_string());

    let instance_name = instance_cfg_content
        .as_deref()
        .and_then(parse_instance_cfg)
        .unwrap_or(fallback_name);

    mods.sort_by_key(|a| a.filename.to_lowercase());
    let mut extra_dirs_found: Vec<String> = extra_dirs.into_iter().collect();
    extra_dirs_found.sort();

    Ok(PrismArchiveAnalysis {
        instance_name,
        mc_version,
        loader,
        loader_version,
        mods,
        extra_dirs_found,
    })
}

/// Extracts `config/`, `defaultconfigs/`, `kubejs/`, `scripts/`, and only the approved `mods/`
/// from a Prism Launcher `.zip` into `server_dir`.
pub fn extract_prism_to_server(
    zip_path: &Path,
    server_dir: &Path,
    selected_mod_zip_paths: &HashSet<String>,
) -> Result<usize, ImporterError> {
    std::fs::create_dir_all(server_dir)?;
    std::fs::create_dir_all(server_dir.join("mods"))?;

    let file = std::fs::File::open(zip_path)?;
    let mut archive = zip::ZipArchive::new(file)?;
    let mut extracted_mods = 0;

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        if entry.is_dir() {
            continue;
        }
        let name = entry.name().replace('\\', "/");
        let Some(rel) = relative_instance_subpath(&name) else {
            continue;
        };

        if rel.starts_with("mods/") {
            if !selected_mod_zip_paths.contains(&name) {
                continue;
            }
            extracted_mods += 1;
        }

        // Guard against zip slip via relative path components
        let rel_path = PathBuf::from(rel);
        if rel_path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            continue;
        }

        let out_path = server_dir.join(&rel_path);
        if let Some(parent) = out_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut out_file = std::fs::File::create(&out_path)?;
        io::copy(&mut entry, &mut out_file)?;
    }

    Ok(extracted_mods)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn make_jar_bytes(manifest_path: &str, content: &str) -> Vec<u8> {
        let mut buf = Vec::new();
        {
            let mut zip = zip::ZipWriter::new(io::Cursor::new(&mut buf));
            let opts = zip::write::SimpleFileOptions::default();
            zip.start_file(manifest_path, opts).expect("start_file");
            zip.write_all(content.as_bytes()).expect("write_all");
            zip.finish().expect("finish");
        }
        buf
    }

    #[test]
    fn test_parse_instance_cfg_and_mmc_pack() {
        let cfg = "InstanceType=OneSix\nname=My Fabric Pack\n";
        assert_eq!(parse_instance_cfg(cfg).as_deref(), Some("My Fabric Pack"));

        let mmc = r#"{
            "components": [
                { "uid": "net.minecraft", "version": "1.21.1" },
                { "uid": "net.fabricmc.fabric-loader", "version": "0.16.5" }
            ],
            "formatVersion": 1
        }"#;
        let (mc, loader, lver) = parse_mmc_pack_json(mmc).expect("Valid mmc-pack");
        assert_eq!(mc, "1.21.1");
        assert_eq!(loader, LoaderKind::Fabric);
        assert_eq!(lver.as_deref(), Some("0.16.5"));
    }

    #[test]
    fn test_inspect_and_extract_prism_zip() {
        let tmp = std::env::temp_dir().join("minepi_prism_zip_test");
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).expect("create tmp");

        let zip_path = tmp.join("test_pack.zip");
        let sodium_jar = make_jar_bytes(
            "fabric.mod.json",
            r#"{"id":"sodium","environment":"client"}"#,
        );
        let lithium_jar =
            make_jar_bytes("fabric.mod.json", r#"{"id":"lithium","environment":"*"}"#);

        {
            let file = std::fs::File::create(&zip_path).expect("create zip");
            let mut zip = zip::ZipWriter::new(file);
            let opts = zip::write::SimpleFileOptions::default();

            zip.start_file("instance.cfg", opts).expect("cfg");
            zip.write_all(b"name=SBC Test Pack\n").expect("write cfg");

            zip.start_file("mmc-pack.json", opts).expect("mmc");
            zip.write_all(
                br#"{"components":[{"uid":"net.minecraft","version":"1.21.1"},{"uid":"net.fabricmc.fabric-loader","version":"0.16.5"}]}"#,
            )
            .expect("write mmc");

            zip.start_file("minecraft/mods/sodium.jar", opts)
                .expect("sodium");
            zip.write_all(&sodium_jar).expect("write sodium");

            zip.start_file("minecraft/mods/lithium.jar", opts)
                .expect("lithium");
            zip.write_all(&lithium_jar).expect("write lithium");

            zip.start_file("minecraft/config/lithium.properties", opts)
                .expect("config");
            zip.write_all(b"mixin.world=true\n").expect("write config");

            zip.finish().expect("finish zip");
        }

        let analysis = inspect_prism_zip(&zip_path).expect("inspect zip");
        assert_eq!(analysis.instance_name, "SBC Test Pack");
        assert_eq!(analysis.mc_version, "1.21.1");
        assert_eq!(analysis.loader, LoaderKind::Fabric);
        assert_eq!(analysis.mods.len(), 2);
        assert!(analysis.extra_dirs_found.contains(&"config".to_string()));

        // Only lithium should be selected
        let mut selected = HashSet::new();
        selected.insert("minecraft/mods/lithium.jar".to_string());

        let server_dir = tmp.join("extracted_server");
        let count =
            extract_prism_to_server(&zip_path, &server_dir, &selected).expect("extract server");
        assert_eq!(count, 1);
        assert!(server_dir.join("mods/lithium.jar").is_file());
        assert!(!server_dir.join("mods/sodium.jar").exists());
        assert!(server_dir.join("config/lithium.properties").is_file());

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
