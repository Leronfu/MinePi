use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use sysinfo::{DiskKind, Disks, System};
use thiserror::Error;
use tracing::{debug, warn};

#[derive(Debug, Error)]
pub enum HardwareProbeError {
    #[error("Failed to read system information: {0}")]
    SystemRead(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StorageType {
    SdCardOrEmmc,
    SsdOrNvme,
    Hdd,
    Unknown,
}

impl StorageType {
    pub fn label(&self) -> &'static str {
        match self {
            StorageType::SdCardOrEmmc => "SD Card / eMMC",
            StorageType::SsdOrNvme => "SSD / NVMe",
            StorageType::Hdd => "HDD",
            StorageType::Unknown => "Unknown",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct StorageInfo {
    pub mount_point: PathBuf,
    pub total_gb: f64,
    pub available_gb: f64,
    pub storage_type: StorageType,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JavaInstallation {
    pub path: PathBuf,
    pub version_raw: String,
    pub major_version: u32,
    pub vendor: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct HardwareReport {
    pub cpu_arch: String,
    pub cpu_brand: String,
    pub cpu_cores: usize,
    pub board_model: Option<String>,
    pub is_sbc: bool,
    pub total_ram_mb: u64,
    pub available_ram_mb: u64,
    pub total_swap_mb: u64,
    pub storage: Option<StorageInfo>,
    pub java_installations: Vec<JavaInstallation>,
}

impl HardwareReport {
    /// Probes the current Linux/WSL host hardware and installed Java runtimes.
    pub fn probe_host(target_dir: &Path) -> Self {
        let env = LinuxSystemEnv;
        probe_hardware(&env, target_dir)
    }
}

/// Abstraction over OS/filesystem/process inspection for unit testing without real SBC hardware.
pub trait SystemEnv {
    fn read_device_tree_model(&self) -> Option<String>;
    fn cpu_arch(&self) -> String;
    fn cpu_info(&self) -> (String, usize);
    fn memory_info(&self) -> (u64, u64, u64);
    fn disk_info(&self, target_path: &Path) -> Option<StorageInfo>;
    fn find_java_binaries(&self) -> Vec<PathBuf>;
    fn query_java_version(&self, java_bin: &Path) -> Option<String>;
}

pub struct LinuxSystemEnv;

impl SystemEnv for LinuxSystemEnv {
    fn read_device_tree_model(&self) -> Option<String> {
        let paths = [
            "/proc/device-tree/model",
            "/sys/firmware/devicetree/base/model",
        ];
        for p in paths {
            if let Ok(bytes) = std::fs::read(p) {
                let text = String::from_utf8_lossy(&bytes)
                    .trim_matches('\0')
                    .trim()
                    .to_string();
                if !text.is_empty() {
                    return Some(text);
                }
            }
        }
        None
    }

    fn cpu_arch(&self) -> String {
        std::env::consts::ARCH.to_string()
    }

    fn cpu_info(&self) -> (String, usize) {
        let mut sys = System::new();
        sys.refresh_cpu_list(sysinfo::CpuRefreshKind::everything());
        let cores = sys.cpus().len().max(1);
        let brand = sys
            .cpus()
            .first()
            .map(|c| c.brand().trim().to_string())
            .filter(|b| !b.is_empty())
            .unwrap_or_else(|| "Unknown CPU".to_string());
        (brand, cores)
    }

    fn memory_info(&self) -> (u64, u64, u64) {
        let mut sys = System::new();
        sys.refresh_memory();
        let total_mb = sys.total_memory() / (1024 * 1024);
        let avail_mb = sys.available_memory() / (1024 * 1024);
        let swap_mb = sys.total_swap() / (1024 * 1024);
        (total_mb, avail_mb, swap_mb)
    }

    fn disk_info(&self, target_path: &Path) -> Option<StorageInfo> {
        let disks = Disks::new_with_refreshed_list();
        let canonical =
            std::fs::canonicalize(target_path).unwrap_or_else(|_| target_path.to_path_buf());

        let best_disk = disks
            .iter()
            .filter(|d| canonical.starts_with(d.mount_point()))
            .max_by_key(|d| d.mount_point().as_os_str().len())
            .or_else(|| disks.first());

        best_disk.map(|disk| {
            let dev_name = disk.name().to_string_lossy().to_lowercase();
            let storage_type = if dev_name.contains("mmcblk") {
                StorageType::SdCardOrEmmc
            } else {
                match disk.kind() {
                    DiskKind::SSD => StorageType::SsdOrNvme,
                    DiskKind::HDD => StorageType::Hdd,
                    DiskKind::Unknown(_) => {
                        if dev_name.contains("nvme") {
                            StorageType::SsdOrNvme
                        } else {
                            StorageType::Unknown
                        }
                    }
                }
            };

            let bytes_per_gb = 1024.0 * 1024.0 * 1024.0;
            StorageInfo {
                mount_point: disk.mount_point().to_path_buf(),
                total_gb: disk.total_space() as f64 / bytes_per_gb,
                available_gb: disk.available_space() as f64 / bytes_per_gb,
                storage_type,
            }
        })
    }

    fn find_java_binaries(&self) -> Vec<PathBuf> {
        let mut candidates = BTreeSet::new();

        // 1. Check PATH via `which java` or manual PATH scan
        if let Ok(path_var) = std::env::var("PATH") {
            for dir in std::env::split_paths(&path_var) {
                let candidate = dir.join("java");
                if candidate.is_file() {
                    let resolved = std::fs::canonicalize(&candidate).unwrap_or(candidate);
                    candidates.insert(resolved);
                }
            }
        }

        // 2. Check JAVA_HOME
        if let Ok(java_home) = std::env::var("JAVA_HOME") {
            let candidate = PathBuf::from(java_home).join("bin").join("java");
            if candidate.is_file() {
                let resolved = std::fs::canonicalize(&candidate).unwrap_or(candidate);
                candidates.insert(resolved);
            }
        }

        // 3. Scan standard Linux JVM directories
        let jvm_roots = ["/usr/lib/jvm", "/usr/java", "/opt/java"];
        for root in jvm_roots {
            if let Ok(entries) = std::fs::read_dir(root) {
                for entry in entries.flatten() {
                    let bin = entry.path().join("bin").join("java");
                    if bin.is_file() {
                        let resolved = std::fs::canonicalize(&bin).unwrap_or(bin);
                        candidates.insert(resolved);
                    }
                }
            }
        }

        candidates.into_iter().collect()
    }

    fn query_java_version(&self, java_bin: &Path) -> Option<String> {
        let output = match Command::new(java_bin).arg("-version").output() {
            Ok(out) => out,
            Err(e) => {
                warn!("Failed to run {:?} -version: {}", java_bin, e);
                return None;
            }
        };

        // `java -version` writes to stderr, though some implementations may use stdout
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let combined = if !stderr.trim().is_empty() {
            stderr.to_string()
        } else {
            stdout.to_string()
        };

        if combined.trim().is_empty() {
            None
        } else {
            Some(combined)
        }
    }
}

/// Probes hardware using the provided `SystemEnv` backend.
pub fn probe_hardware(env: &dyn SystemEnv, target_dir: &Path) -> HardwareReport {
    let cpu_arch = env.cpu_arch();
    let (cpu_brand, cpu_cores) = env.cpu_info();
    let board_model = env.read_device_tree_model();
    let (total_ram_mb, available_ram_mb, total_swap_mb) = env.memory_info();
    let storage = env.disk_info(target_dir);

    let is_sbc = detect_sbc(board_model.as_deref(), &cpu_arch);

    let java_bins = env.find_java_binaries();
    let mut java_installations = Vec::new();
    for bin in java_bins {
        if let Some(raw_output) = env.query_java_version(&bin) {
            if let Some(parsed) = parse_java_output(&bin, &raw_output) {
                debug!("Detected Java {}: {:?}", parsed.major_version, parsed.path);
                java_installations.push(parsed);
            }
        }
    }
    // Sort newest Java major version first
    java_installations.sort_by_key(|a| std::cmp::Reverse(a.major_version));

    HardwareReport {
        cpu_arch,
        cpu_brand,
        cpu_cores,
        board_model,
        is_sbc,
        total_ram_mb,
        available_ram_mb,
        total_swap_mb,
        storage,
        java_installations,
    }
}

fn detect_sbc(board_model: Option<&str>, cpu_arch: &str) -> bool {
    if let Some(model) = board_model {
        let lower = model.to_lowercase();
        if lower.contains("raspberry pi")
            || lower.contains("orange pi")
            || lower.contains("rock pi")
            || lower.contains("banana pi")
            || lower.contains("radxa")
            || lower.contains("odroid")
            || lower.contains("pine64")
        {
            return true;
        }
    }
    cpu_arch.starts_with("arm") || cpu_arch == "aarch64"
}

/// Parses `java -version` output into a `JavaInstallation`.
pub fn parse_java_output(path: &Path, output: &str) -> Option<JavaInstallation> {
    let first_line = output.lines().next()?.trim();
    let version_raw = extract_quoted_version(first_line).unwrap_or_else(|| first_line.to_string());
    let major_version = parse_java_major_version(&version_raw)?;

    let lower = output.to_lowercase();
    let vendor = if lower.contains("temurin") || lower.contains("adoptium") {
        Some("Eclipse Temurin".to_string())
    } else if lower.contains("openjdk") {
        Some("OpenJDK".to_string())
    } else if lower.contains("graalvm") {
        Some("GraalVM".to_string())
    } else if lower.contains("corretto") {
        Some("Amazon Corretto".to_string())
    } else {
        None
    };

    Some(JavaInstallation {
        path: path.to_path_buf(),
        version_raw,
        major_version,
        vendor,
    })
}

fn extract_quoted_version(line: &str) -> Option<String> {
    let start = line.find('"')?;
    let rest = &line[start + 1..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

/// Extracts major version from Java version string (e.g. "1.8.0_402" -> 8, "21.0.5" -> 21, "17" -> 17).
pub fn parse_java_major_version(version: &str) -> Option<u32> {
    let cleaned = version.trim();
    let mut parts = cleaned.split(['.', '-', '_', '+']);
    let first = parts.next()?.parse::<u32>().ok()?;
    if first == 1 {
        parts.next().and_then(|s| s.parse::<u32>().ok())
    } else {
        Some(first)
    }
}
