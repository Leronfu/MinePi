//! Integration with itzg/mc-image-helper (Apache-2.0) and Java runtime checks.

use crate::hardware::{JavaInstallation, LoaderKind};
use serde::Deserialize;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use thiserror::Error;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::mpsc;
use tracing::{debug, info};

const GITHUB_LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/itzg/mc-image-helper/releases/latest";
const USER_AGENT: &str = "MinePi/0.1.0 (https://github.com/Leronfu/MinePi)";

#[derive(Debug, Error)]
pub enum HelperError {
    #[error("HTTP request failed: {0}")]
    Http(#[from] reqwest::Error),

    #[error("I/O error: {0}")]
    Io(#[from] io::Error),

    #[error("Archive extraction error: {0}")]
    Zip(#[from] zip::result::ZipError),

    #[error("No compatible mc-image-helper zip asset found in latest release")]
    MissingReleaseAsset,

    #[error("mc-image-helper executable not found after extraction in {0:?}")]
    ExecutableNotFound(PathBuf),

    #[error("mc-image-helper exited with status {code}: {message}")]
    CommandFailed { code: i32, message: String },
}

#[derive(Debug, Clone)]
pub enum HelperProgress {
    CheckingCache,
    DownloadingRelease { percent: u16, message: String },
    Extracting,
    RunningCommand { line: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JavaMissingInfo {
    pub required_major: u32,
    pub install_hint: String,
}

/// Returns the minimum required Java major version for a given Minecraft version.
pub fn required_java_for_mc(mc_version: &str) -> u32 {
    let parts: Vec<u32> = mc_version
        .split('.')
        .filter_map(|p| p.parse::<u32>().ok())
        .collect();

    let minor = parts.get(1).copied().unwrap_or(21);
    let patch = parts.get(2).copied().unwrap_or(0);

    if minor > 20 || (minor == 20 && patch >= 5) {
        21
    } else if minor >= 18 {
        17
    } else if minor == 17 {
        16
    } else {
        8
    }
}

/// Checks if any installed Java runtime satisfies the requirement for `mc_version`.
pub fn check_java_for_version<'a>(
    installations: &'a [JavaInstallation],
    mc_version: &str,
) -> Result<&'a JavaInstallation, JavaMissingInfo> {
    let required = required_java_for_mc(mc_version);

    // Prefer exact match first, otherwise lowest compatible version >= required
    let exact = installations.iter().find(|j| j.major_version == required);
    if let Some(java) = exact {
        return Ok(java);
    }

    if let Some(java) = installations
        .iter()
        .filter(|j| j.major_version >= required)
        .min_by_key(|j| j.major_version)
    {
        return Ok(java);
    }

    let pkg = match required {
        8 => "openjdk-8-jre-headless",
        16 | 17 => "openjdk-17-jre-headless",
        _ => "openjdk-21-jre-headless",
    };

    Err(JavaMissingInfo {
        required_major: required,
        install_hint: format!(
            "Java {}+ is required. Install on Debian/Ubuntu: sudo apt update && sudo apt install -y {}",
            required, pkg
        ),
    })
}

/// Builds CLI arguments for `mc-image-helper` to install the requested loader and version.
pub fn build_install_args(
    loader: LoaderKind,
    mc_version: &str,
    output_dir: &Path,
    results_file: &Path,
) -> Vec<String> {
    let out = output_dir.to_string_lossy().to_string();
    let res = results_file.to_string_lossy().to_string();

    match loader {
        LoaderKind::Paper => vec![
            "install-paper".to_string(),
            format!("--version={}", mc_version),
            format!("--output-directory={}", out),
            format!("--results-file={}", res),
        ],
        LoaderKind::Purpur => vec![
            "install-purpur".to_string(),
            format!("--version={}", mc_version),
            format!("--output-directory={}", out),
            format!("--results-file={}", res),
        ],
        LoaderKind::Fabric => vec![
            "install-fabric-loader".to_string(),
            format!("--minecraft-version={}", mc_version),
            format!("--output-directory={}", out),
            format!("--results-file={}", res),
        ],
        LoaderKind::Quilt => vec![
            "install-quilt".to_string(),
            format!("--minecraft-version={}", mc_version),
            format!("--output-directory={}", out),
            format!("--results-file={}", res),
        ],
        LoaderKind::Forge => vec![
            "install-forge".to_string(),
            format!("--minecraft-version={}", mc_version),
            format!("--output-directory={}", out),
            format!("--results-file={}", res),
        ],
        LoaderKind::NeoForge => vec![
            "install-neoforge".to_string(),
            format!("--minecraft-version={}", mc_version),
            format!("--output-directory={}", out),
            format!("--results-file={}", res),
        ],
        LoaderKind::Vanilla => vec![
            "install-vanilla".to_string(),
            format!("--version={}", mc_version),
            format!("--output-directory={}", out),
            format!("--results-file={}", res),
        ],
    }
}

/// Parses `SERVER=...` from the `--results-file` key=value output produced by `mc-image-helper`.
pub fn parse_results_file(content: &str) -> Option<PathBuf> {
    for line in content.lines() {
        let trimmed = line.trim();
        if let Some(val) = trimmed.strip_prefix("SERVER=") {
            let unquoted = val.trim_matches('"').trim_matches('\'').trim();
            if !unquoted.is_empty() {
                return Some(PathBuf::from(unquoted));
            }
        }
    }
    None
}

#[derive(Debug, Deserialize)]
struct GithubRelease {
    tag_name: String,
    assets: Vec<GithubAsset>,
}

#[derive(Debug, Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
}

#[derive(Debug, Clone)]
pub struct InstallResult {
    pub server_entrypoint: PathBuf,
}

#[derive(Debug, Clone, Default)]
pub struct McImageHelper {
    pub tools_cache_dir: PathBuf,
}

impl McImageHelper {
    pub fn new(tools_cache_dir: PathBuf) -> Self {
        Self { tools_cache_dir }
    }

    pub fn helper_root(&self) -> PathBuf {
        self.tools_cache_dir.join("mc-image-helper")
    }

    /// Searches the local cache for the `mc-image-helper` launcher script.
    pub fn find_executable(&self) -> Option<PathBuf> {
        let root = self.helper_root();
        let direct = root.join("bin").join("mc-image-helper");
        if direct.is_file() {
            return Some(direct);
        }

        if let Ok(entries) = std::fs::read_dir(&root) {
            for entry in entries.flatten() {
                let candidate = entry.path().join("bin").join("mc-image-helper");
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
        None
    }

    /// Ensures `itzg/mc-image-helper` is downloaded and extracted in `~/.cache/minepi/tools/mc-image-helper`.
    pub async fn ensure_installed(
        &self,
        client: &reqwest::Client,
        progress_tx: Option<&mpsc::UnboundedSender<HelperProgress>>,
    ) -> Result<PathBuf, HelperError> {
        if let Some(tx) = progress_tx {
            let _ = tx.send(HelperProgress::CheckingCache);
        }

        if let Some(exe) = self.find_executable() {
            debug!("Found cached mc-image-helper at {:?}", exe);
            return Ok(exe);
        }

        info!("Downloading latest itzg/mc-image-helper release...");
        let release: GithubRelease = client
            .get(GITHUB_LATEST_RELEASE_URL)
            .header(reqwest::header::USER_AGENT, USER_AGENT)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;

        let asset = release
            .assets
            .iter()
            .find(|a| a.name.ends_with(".zip") && !a.name.ends_with(".sha256"))
            .ok_or(HelperError::MissingReleaseAsset)?;

        if let Some(tx) = progress_tx {
            let _ = tx.send(HelperProgress::DownloadingRelease {
                percent: 15,
                message: format!("Downloading mc-image-helper {}...", release.tag_name),
            });
        }

        let response = client
            .get(&asset.browser_download_url)
            .header(reqwest::header::USER_AGENT, USER_AGENT)
            .send()
            .await?
            .error_for_status()?;

        let bytes = response.bytes().await?;

        if let Some(tx) = progress_tx {
            let _ = tx.send(HelperProgress::Extracting);
        }

        let helper_root = self.helper_root();
        tokio::task::spawn_blocking(move || extract_zip_bytes(&bytes, &helper_root))
            .await
            .map_err(|e| HelperError::Io(io::Error::other(e.to_string())))??;

        self.find_executable()
            .ok_or_else(|| HelperError::ExecutableNotFound(self.helper_root()))
    }

    /// Executes `mc-image-helper` to download and prepare the server jar in `output_dir`.
    pub async fn install_server(
        &self,
        helper_bin: &Path,
        loader: LoaderKind,
        mc_version: &str,
        output_dir: &Path,
        progress_tx: Option<&mpsc::UnboundedSender<HelperProgress>>,
    ) -> Result<InstallResult, HelperError> {
        std::fs::create_dir_all(output_dir)?;
        let results_file = output_dir.join(".minepi-helper-results.env");
        let args = build_install_args(loader, mc_version, output_dir, &results_file);

        info!("Running mc-image-helper with args: {:?}", args);

        let mut child = Command::new(helper_bin)
            .args(&args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;

        let stdout = child.stdout.take();
        let stderr = child.stderr.take();

        let tx_out = progress_tx.cloned();
        let stdout_task = tokio::spawn(async move {
            let mut last_lines = Vec::new();
            if let Some(out) = stdout {
                let mut reader = BufReader::new(out).lines();
                while let Ok(Some(line)) = reader.next_line().await {
                    debug!("[mc-image-helper stdout] {}", line);
                    if let Some(tx) = &tx_out {
                        let _ = tx.send(HelperProgress::RunningCommand { line: line.clone() });
                    }
                    last_lines.push(line);
                    if last_lines.len() > 20 {
                        last_lines.remove(0);
                    }
                }
            }
            last_lines
        });

        let tx_err = progress_tx.cloned();
        let stderr_task = tokio::spawn(async move {
            let mut last_lines = Vec::new();
            if let Some(err) = stderr {
                let mut reader = BufReader::new(err).lines();
                while let Ok(Some(line)) = reader.next_line().await {
                    debug!("[mc-image-helper stderr] {}", line);
                    if let Some(tx) = &tx_err {
                        let _ = tx.send(HelperProgress::RunningCommand { line: line.clone() });
                    }
                    last_lines.push(line);
                    if last_lines.len() > 20 {
                        last_lines.remove(0);
                    }
                }
            }
            last_lines
        });

        let status = child.wait().await?;
        let _out_lines = stdout_task.await.unwrap_or_default();
        let err_lines = stderr_task.await.unwrap_or_default();

        if !status.success() {
            let code = status.code().unwrap_or(-1);
            let msg = if err_lines.is_empty() {
                "Unknown error".to_string()
            } else {
                err_lines.join(" | ")
            };
            return Err(HelperError::CommandFailed { code, message: msg });
        }

        let entrypoint = if results_file.is_file() {
            let content = std::fs::read_to_string(&results_file)?;
            let _ = std::fs::remove_file(&results_file);
            parse_results_file(&content).unwrap_or_else(|| output_dir.join("server.jar"))
        } else {
            output_dir.join("server.jar")
        };

        Ok(InstallResult {
            server_entrypoint: entrypoint,
        })
    }
}

fn extract_zip_bytes(bytes: &[u8], dest_dir: &Path) -> Result<(), HelperError> {
    std::fs::create_dir_all(dest_dir)?;
    let cursor = io::Cursor::new(bytes);
    let mut archive = zip::ZipArchive::new(cursor)?;

    for i in 0..archive.len() {
        let mut file = archive.by_index(i)?;
        let Some(enclosed) = file.enclosed_name() else {
            continue;
        };
        let out_path = dest_dir.join(enclosed);

        if file.is_dir() {
            std::fs::create_dir_all(&out_path)?;
        } else {
            if let Some(parent) = out_path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut out_file = std::fs::File::create(&out_path)?;
            io::copy(&mut file, &mut out_file)?;

            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if let Some(mode) = file.unix_mode() {
                    let _ =
                        std::fs::set_permissions(&out_path, std::fs::Permissions::from_mode(mode));
                } else if out_path.file_name().and_then(|n| n.to_str()) == Some("mc-image-helper") {
                    let _ =
                        std::fs::set_permissions(&out_path, std::fs::Permissions::from_mode(0o755));
                }
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_required_java_for_mc() {
        assert_eq!(required_java_for_mc("1.12.2"), 8);
        assert_eq!(required_java_for_mc("1.16.5"), 8);
        assert_eq!(required_java_for_mc("1.17.1"), 16);
        assert_eq!(required_java_for_mc("1.20.4"), 17);
        assert_eq!(required_java_for_mc("1.20.6"), 21);
        assert_eq!(required_java_for_mc("1.21.4"), 21);
    }

    #[test]
    fn test_check_java_for_version() {
        let javas = vec![
            JavaInstallation {
                path: PathBuf::from("/usr/lib/jvm/java-17/bin/java"),
                version_raw: "17.0.12".to_string(),
                major_version: 17,
                vendor: Some("OpenJDK".to_string()),
            },
            JavaInstallation {
                path: PathBuf::from("/usr/lib/jvm/java-21/bin/java"),
                version_raw: "21.0.5".to_string(),
                major_version: 21,
                vendor: Some("OpenJDK".to_string()),
            },
        ];

        let ok_21 = check_java_for_version(&javas, "1.21.4").expect("Should find Java 21");
        assert_eq!(ok_21.major_version, 21);

        let ok_17 = check_java_for_version(&javas, "1.20.4").expect("Should find Java 17");
        assert_eq!(ok_17.major_version, 17);

        let empty: Vec<JavaInstallation> = vec![];
        let missing = check_java_for_version(&empty, "1.21.4").expect_err("Should report missing");
        assert_eq!(missing.required_major, 21);
        assert!(missing.install_hint.contains("openjdk-21-jre-headless"));
    }

    #[test]
    fn test_build_install_args() {
        let out = Path::new("/tmp/srv");
        let res = Path::new("/tmp/srv/.results");

        let paper = build_install_args(LoaderKind::Paper, "1.21.4", out, res);
        assert_eq!(paper[0], "install-paper");
        assert!(paper.contains(&"--version=1.21.4".to_string()));

        let fabric = build_install_args(LoaderKind::Fabric, "1.21.1", out, res);
        assert_eq!(fabric[0], "install-fabric-loader");
        assert!(fabric.contains(&"--minecraft-version=1.21.1".to_string()));
    }

    #[test]
    fn test_parse_results_file() {
        let sample = "VERSION=1.21.4\nSERVER=/home/pi/servers/test/paper-1.21.4.jar\n";
        let parsed = parse_results_file(sample).expect("Should parse SERVER path");
        assert_eq!(
            parsed,
            PathBuf::from("/home/pi/servers/test/paper-1.21.4.jar")
        );
    }
}
