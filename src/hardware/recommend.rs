use super::probe::{HardwareReport, StorageType};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HardwareTier {
    /// <= 1.5 GB RAM (e.g., Raspberry Pi 3B+, Zero 2W)
    Tier1Low,
    /// 2 - 4 GB RAM (e.g., Raspberry Pi 4 2GB/4GB)
    Tier2Mid,
    /// 8+ GB RAM (e.g., Raspberry Pi 5 8GB, Mini-PC)
    Tier3High,
}

impl HardwareTier {
    pub fn label(&self) -> &'static str {
        match self {
            HardwareTier::Tier1Low => "Tier 1 (Low RAM: <= 1 GB)",
            HardwareTier::Tier2Mid => "Tier 2 (Mid RAM: 2-4 GB)",
            HardwareTier::Tier3High => "Tier 3 (High RAM: 8+ GB)",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LoaderKind {
    Paper,
    Purpur,
    Fabric,
    Quilt,
    NeoForge,
    Forge,
    Vanilla,
}

impl LoaderKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            LoaderKind::Paper => "Paper",
            LoaderKind::Purpur => "Purpur",
            LoaderKind::Fabric => "Fabric",
            LoaderKind::Quilt => "Quilt",
            LoaderKind::NeoForge => "NeoForge",
            LoaderKind::Forge => "Forge",
            LoaderKind::Vanilla => "Vanilla",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerPreset {
    pub id: String,
    pub name: String,
    pub description: String,
    pub mc_version: String,
    pub loader: LoaderKind,
    pub recommended_xmx_mb: u32,
    pub recommended_xms_mb: u32,
    pub view_distance: u8,
    pub simulation_distance: u8,
    pub required_java_major: u32,
    pub optimization_mods: Vec<String>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MinecraftVersionInfo {
    pub version: String,
    pub required_java: u32,
    pub supported_loaders: Vec<LoaderKind>,
    pub min_recommended_ram_mb: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JavaCompatibilitySummary {
    pub has_java_8: bool,
    pub has_java_17: bool,
    pub has_java_21: bool,
    pub highest_major: Option<u32>,
}

#[derive(Debug, Clone)]
pub struct RecommendationReport {
    pub hardware: HardwareReport,
    pub tier: HardwareTier,
    pub tier_label: String,
    pub recommended_presets: Vec<ServerPreset>,
    pub all_versions: Vec<MinecraftVersionInfo>,
    pub warnings: Vec<String>,
    pub java_summary: JavaCompatibilitySummary,
}

/// Classifies host RAM into a hardware tier.
/// Thresholds account for reserved GPU/kernel memory on Raspberry Pi boards
/// (e.g., a 2GB RPi 4 reports ~1850 MB, a 1GB RPi 3B+ reports ~920 MB).
pub fn classify_tier(total_ram_mb: u64) -> HardwareTier {
    if total_ram_mb < 1536 {
        HardwareTier::Tier1Low
    } else if total_ram_mb < 6144 {
        HardwareTier::Tier2Mid
    } else {
        HardwareTier::Tier3High
    }
}

/// Calculates safe `-Xmx` allocation in MB leaving enough headroom for the OS.
pub fn calculate_recommended_xmx_mb(total_ram_mb: u64, tier: HardwareTier) -> u32 {
    let xmx = match tier {
        HardwareTier::Tier1Low => {
            // Leave at least 384 MB for OS on 1 GB boards; cap at 768 MB.
            total_ram_mb.saturating_sub(384).clamp(384, 768)
        }
        HardwareTier::Tier2Mid => {
            // Leave 768 MB on 2 GB boards, 1024 MB on 4 GB boards.
            let os_reserve = if total_ram_mb <= 2560 { 768 } else { 1024 };
            total_ram_mb.saturating_sub(os_reserve).clamp(1024, 3584)
        }
        HardwareTier::Tier3High => {
            // Recommend 4-6 GB for smooth gameplay without starving OS/page cache.
            total_ram_mb.saturating_sub(2048).clamp(4096, 6144)
        }
    };
    xmx as u32
}

/// Builds `MinecraftVersionInfo` metadata dynamically for any Minecraft release string.
pub fn build_version_info(version: &str) -> MinecraftVersionInfo {
    let parts: Vec<u32> = version
        .split('.')
        .filter_map(|p| p.parse::<u32>().ok())
        .collect();
    let minor = parts.get(1).copied().unwrap_or(21);
    let patch = parts.get(2).copied().unwrap_or(0);

    let required_java = if minor > 20 || (minor == 20 && patch >= 5) {
        21
    } else if minor >= 18 {
        17
    } else if minor == 17 {
        16
    } else {
        8
    };

    let min_recommended_ram_mb = if minor >= 21 {
        2048
    } else if minor >= 18 {
        1536
    } else if minor >= 13 {
        1024
    } else {
        512
    };

    let mut supported_loaders = Vec::new();
    if minor >= 8 {
        supported_loaders.push(LoaderKind::Paper);
    }
    if minor >= 14 {
        supported_loaders.push(LoaderKind::Purpur);
    }
    if minor >= 14 {
        supported_loaders.push(LoaderKind::Fabric);
        supported_loaders.push(LoaderKind::Quilt);
    }
    if minor > 20 || (minor == 20 && patch >= 2) {
        supported_loaders.push(LoaderKind::NeoForge);
    }
    if minor >= 7 {
        supported_loaders.push(LoaderKind::Forge);
    }
    supported_loaders.push(LoaderKind::Vanilla);

    MinecraftVersionInfo {
        version: version.to_string(),
        required_java,
        supported_loaders,
        min_recommended_ram_mb,
    }
}

/// Returns the built-in offline catalog of Minecraft release versions.
pub fn available_minecraft_versions() -> Vec<MinecraftVersionInfo> {
    const VERSIONS: &[&str] = &[
        "1.21.5", "1.21.4", "1.21.3", "1.21.2", "1.21.1", "1.21", "1.20.6", "1.20.5", "1.20.4",
        "1.20.3", "1.20.2", "1.20.1", "1.20", "1.19.4", "1.19.3", "1.19.2", "1.19.1", "1.19",
        "1.18.2", "1.18.1", "1.18", "1.17.1", "1.17", "1.16.5", "1.16.4", "1.16.3", "1.16.2",
        "1.16.1", "1.15.2", "1.14.4", "1.13.2", "1.12.2", "1.12.1", "1.12", "1.11.2", "1.10.2",
        "1.9.4", "1.8.9", "1.8.8", "1.7.10",
    ];
    VERSIONS.iter().map(|v| build_version_info(v)).collect()
}

#[derive(Debug, Deserialize)]
struct MojangManifest {
    versions: Vec<MojangVersionEntry>,
}

#[derive(Debug, Deserialize)]
struct MojangVersionEntry {
    id: String,
    #[serde(rename = "type")]
    kind: String,
}

/// Fetches all official Minecraft release versions from Mojang's version manifest.
pub async fn fetch_mojang_release_versions(
    client: &reqwest::Client,
) -> Result<Vec<MinecraftVersionInfo>, reqwest::Error> {
    let manifest: MojangManifest = client
        .get("https://piston-meta.mojang.com/mc/game/version_manifest_v2.json")
        .header(reqwest::header::USER_AGENT, "MinePi/0.1.0")
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;

    Ok(manifest
        .versions
        .into_iter()
        .filter(|v| v.kind == "release")
        .map(|v| build_version_info(&v.id))
        .collect())
}

/// Generates tailored server presets and system warnings for the probed hardware.
pub fn recommend_for_hardware(hardware: HardwareReport) -> RecommendationReport {
    let tier = classify_tier(hardware.total_ram_mb);
    let xmx = calculate_recommended_xmx_mb(hardware.total_ram_mb, tier);
    let mut warnings = Vec::new();

    if hardware.total_ram_mb < 1536 {
        warnings.push(
            "Detected <= 1 GB RAM. High load and OOM are possible when generating new chunks; zram/swap and strict view-distance=5 are recommended."
                .to_string(),
        );
        if hardware.total_swap_mb == 0 {
            warnings.push(
                "Swap is not configured. On 1 GB RAM devices, enabling zram or a swap file (>= 1 GB) is recommended."
                    .to_string(),
            );
        }
    }

    if let Some(storage) = &hardware.storage {
        if storage.storage_type == StorageType::SdCardOrEmmc {
            warnings.push(
                "SD card / eMMC detected. Frequent chunk writes may wear the card; consider lowering autosave frequency or using a USB SSD."
                    .to_string(),
            );
        }
        if storage.available_gb < 5.0 {
            warnings.push(format!(
                "Low free disk space ({:.1} GB). At least 5 GB is recommended for world data, backups, and server jar.",
                storage.available_gb
            ));
        }
    }

    let java_summary = JavaCompatibilitySummary {
        has_java_8: hardware
            .java_installations
            .iter()
            .any(|j| j.major_version == 8),
        has_java_17: hardware
            .java_installations
            .iter()
            .any(|j| j.major_version == 17),
        has_java_21: hardware
            .java_installations
            .iter()
            .any(|j| j.major_version >= 21),
        highest_major: hardware
            .java_installations
            .iter()
            .map(|j| j.major_version)
            .max(),
    };

    if hardware.java_installations.is_empty() {
        warnings.push(
            "Java not found on system. OpenJDK 17 or 21 will be required before starting a server."
                .to_string(),
        );
    }

    let recommended_presets = match tier {
        HardwareTier::Tier1Low => vec![
            ServerPreset {
                id: "tier1-paper-1.16.5".to_string(),
                name: "Paper 1.16.5 (Optimal for <= 1 GB)".to_string(),
                description: "Lightweight Paper core with strict view-distance limits for low-RAM SBCs."
                    .to_string(),
                mc_version: "1.16.5".to_string(),
                loader: LoaderKind::Paper,
                recommended_xmx_mb: xmx,
                recommended_xms_mb: (xmx / 2).max(256),
                view_distance: 5,
                simulation_distance: 4,
                required_java_major: 16,
                optimization_mods: vec![],
                warnings: vec![
                    "Recommended max 2-4 concurrent players.".to_string(),
                ],
            },
            ServerPreset {
                id: "tier1-paper-1.12.2".to_string(),
                name: "Paper 1.12.2 (Maximum Performance)".to_string(),
                description: "Classic version with minimal RAM and CPU footprint (ideal for RPi 3 / Zero 2W)."
                    .to_string(),
                mc_version: "1.12.2".to_string(),
                loader: LoaderKind::Paper,
                recommended_xmx_mb: xmx,
                recommended_xms_mb: (xmx / 2).max(256),
                view_distance: 5,
                simulation_distance: 4,
                required_java_major: 8,
                optimization_mods: vec![],
                warnings: vec![
                    "Requires Java 8.".to_string(),
                ],
            },
        ],
        HardwareTier::Tier2Mid => vec![
            ServerPreset {
                id: "tier2-purpur-1.21.4".to_string(),
                name: "Purpur 1.21.4 (Optimized Vanilla + Plugins)".to_string(),
                description: "Paper fork with extended performance tuning for 2-4 GB RAM."
                    .to_string(),
                mc_version: "1.21.4".to_string(),
                loader: LoaderKind::Purpur,
                recommended_xmx_mb: xmx,
                recommended_xms_mb: xmx,
                view_distance: 7,
                simulation_distance: 5,
                required_java_major: 21,
                optimization_mods: vec![],
                warnings: vec![],
            },
            ServerPreset {
                id: "tier2-fabric-1.21.1".to_string(),
                name: "Fabric 1.21.1 + SBC Performance Pack".to_string(),
                description: "Modern Fabric server with optimization mods (Lithium, FerriteCore, Krypton)."
                    .to_string(),
                mc_version: "1.21.1".to_string(),
                loader: LoaderKind::Fabric,
                recommended_xmx_mb: xmx,
                recommended_xms_mb: xmx,
                view_distance: 7,
                simulation_distance: 5,
                required_java_major: 21,
                optimization_mods: vec![
                    "Lithium".to_string(),
                    "FerriteCore".to_string(),
                    "Krypton".to_string(),
                    "ModernFix".to_string(),
                ],
                warnings: vec![],
            },
            ServerPreset {
                id: "tier2-purpur-1.20.4".to_string(),
                name: "Purpur 1.20.4 (Stable LTS / Java 17)".to_string(),
                description: "Battle-tested version with broad plugin support and great stability on RPi 4."
                    .to_string(),
                mc_version: "1.20.4".to_string(),
                loader: LoaderKind::Purpur,
                recommended_xmx_mb: xmx,
                recommended_xms_mb: xmx,
                view_distance: 8,
                simulation_distance: 5,
                required_java_major: 17,
                optimization_mods: vec![],
                warnings: vec![],
            },
        ],
        HardwareTier::Tier3High => vec![
            ServerPreset {
                id: "tier3-purpur-1.21.4".to_string(),
                name: "Purpur 1.21.4 (High Performance)".to_string(),
                description: "Maximum comfort and high view distance for 8+ GB RAM (RPi 5 / Mini-PC)."
                    .to_string(),
                mc_version: "1.21.4".to_string(),
                loader: LoaderKind::Purpur,
                recommended_xmx_mb: xmx,
                recommended_xms_mb: xmx,
                view_distance: 10,
                simulation_distance: 6,
                required_java_major: 21,
                optimization_mods: vec![],
                warnings: vec![],
            },
            ServerPreset {
                id: "tier3-fabric-1.21.4".to_string(),
                name: "Fabric 1.21.4 + Performance Pack".to_string(),
                description: "Modded server with high-performance optimizations."
                    .to_string(),
                mc_version: "1.21.4".to_string(),
                loader: LoaderKind::Fabric,
                recommended_xmx_mb: xmx,
                recommended_xms_mb: xmx,
                view_distance: 10,
                simulation_distance: 6,
                required_java_major: 21,
                optimization_mods: vec![
                    "Lithium".to_string(),
                    "FerriteCore".to_string(),
                    "Krypton".to_string(),
                ],
                warnings: vec![],
            },
            ServerPreset {
                id: "tier3-neoforge-1.21.1".to_string(),
                name: "NeoForge 1.21.1 (Heavy Modpacks)".to_string(),
                description: "Suitable for large modpacks on 8+ GB RAM."
                    .to_string(),
                mc_version: "1.21.1".to_string(),
                loader: LoaderKind::NeoForge,
                recommended_xmx_mb: xmx,
                recommended_xms_mb: xmx,
                view_distance: 8,
                simulation_distance: 6,
                required_java_major: 21,
                optimization_mods: vec!["FerriteCore".to_string(), "ModernFix".to_string()],
                warnings: vec![],
            },
        ],
    };

    RecommendationReport {
        hardware,
        tier,
        tier_label: tier.label().to_string(),
        recommended_presets,
        all_versions: available_minecraft_versions(),
        warnings,
        java_summary,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hardware::probe::{
        parse_java_major_version, parse_java_output, probe_hardware, StorageInfo, SystemEnv,
    };
    use std::path::{Path, PathBuf};

    struct MockSystemEnv {
        model: Option<String>,
        arch: String,
        cpu_brand: String,
        cores: usize,
        total_ram_mb: u64,
        available_ram_mb: u64,
        swap_mb: u64,
        storage: Option<StorageInfo>,
        java_outputs: Vec<(PathBuf, String)>,
    }

    impl SystemEnv for MockSystemEnv {
        fn read_device_tree_model(&self) -> Option<String> {
            self.model.clone()
        }

        fn cpu_arch(&self) -> String {
            self.arch.clone()
        }

        fn cpu_info(&self) -> (String, usize) {
            (self.cpu_brand.clone(), self.cores)
        }

        fn memory_info(&self) -> (u64, u64, u64) {
            (self.total_ram_mb, self.available_ram_mb, self.swap_mb)
        }

        fn disk_info(&self, _target_path: &Path) -> Option<StorageInfo> {
            self.storage.clone()
        }

        fn find_java_binaries(&self) -> Vec<PathBuf> {
            self.java_outputs.iter().map(|(p, _)| p.clone()).collect()
        }

        fn query_java_version(&self, java_bin: &Path) -> Option<String> {
            self.java_outputs
                .iter()
                .find(|(p, _)| p == java_bin)
                .map(|(_, out)| out.clone())
        }
    }

    #[test]
    fn test_java_version_parsing() {
        assert_eq!(parse_java_major_version("1.8.0_402"), Some(8));
        assert_eq!(parse_java_major_version("17.0.10"), Some(17));
        assert_eq!(parse_java_major_version("21.0.5+11"), Some(21));

        let raw_21 = "openjdk version \"21.0.13.1\" 2026-11-17\nOpenJDK Runtime Environment";
        let parsed =
            parse_java_output(Path::new("/usr/bin/java"), raw_21).expect("Should parse Java 21");
        assert_eq!(parsed.major_version, 21);
        assert_eq!(parsed.vendor.as_deref(), Some("OpenJDK"));
    }

    #[test]
    fn test_rpi_3b_plus_tier1_profile() {
        let env = MockSystemEnv {
            model: Some("Raspberry Pi 3 Model B Plus Rev 1.3".to_string()),
            arch: "aarch64".to_string(),
            cpu_brand: "ARM Cortex-A53".to_string(),
            cores: 4,
            total_ram_mb: 940,
            available_ram_mb: 720,
            swap_mb: 0,
            storage: Some(StorageInfo {
                mount_point: PathBuf::from("/"),
                total_gb: 32.0,
                available_gb: 18.0,
                storage_type: StorageType::SdCardOrEmmc,
            }),
            java_outputs: vec![(
                PathBuf::from("/usr/lib/jvm/java-8-openjdk-arm64/bin/java"),
                "openjdk version \"1.8.0_402\"\nOpenJDK 64-Bit Server VM".to_string(),
            )],
        };

        let hw = probe_hardware(&env, Path::new("/home/pi/.local/share/minepi"));
        assert!(hw.is_sbc);
        assert_eq!(
            hw.board_model.as_deref(),
            Some("Raspberry Pi 3 Model B Plus Rev 1.3")
        );
        assert_eq!(hw.java_installations.len(), 1);
        assert_eq!(hw.java_installations[0].major_version, 8);

        let rec = recommend_for_hardware(hw);
        assert_eq!(rec.tier, HardwareTier::Tier1Low);
        assert!(!rec.recommended_presets.is_empty());
        assert!(rec
            .recommended_presets
            .iter()
            .all(|p| p.view_distance == 5 && p.recommended_xmx_mb <= 768));
        assert!(rec.warnings.iter().any(|w| w.contains("Swap")));
        assert!(rec.warnings.iter().any(|w| w.contains("SD card")));
        assert!(rec.java_summary.has_java_8);
        assert!(!rec.all_versions.is_empty());
    }

    #[test]
    fn test_rpi_4_4gb_tier2_profile() {
        let env = MockSystemEnv {
            model: Some("Raspberry Pi 4 Model B Rev 1.4".to_string()),
            arch: "aarch64".to_string(),
            cpu_brand: "ARM Cortex-A72".to_string(),
            cores: 4,
            total_ram_mb: 3840,
            available_ram_mb: 3400,
            swap_mb: 1024,
            storage: Some(StorageInfo {
                mount_point: PathBuf::from("/"),
                total_gb: 128.0,
                available_gb: 90.0,
                storage_type: StorageType::SsdOrNvme,
            }),
            java_outputs: vec![
                (
                    PathBuf::from("/usr/lib/jvm/java-21-openjdk-arm64/bin/java"),
                    "openjdk version \"21.0.5\" 2024-10-15\nOpenJDK 64-Bit Server VM".to_string(),
                ),
                (
                    PathBuf::from("/usr/lib/jvm/java-17-openjdk-arm64/bin/java"),
                    "openjdk version \"17.0.12\" 2024-07-16\nOpenJDK 64-Bit Server VM".to_string(),
                ),
            ],
        };

        let hw = probe_hardware(&env, Path::new("/home/pi/.local/share/minepi"));
        assert!(hw.is_sbc);
        assert_eq!(hw.java_installations.len(), 2);
        assert_eq!(hw.java_installations[0].major_version, 21);

        let rec = recommend_for_hardware(hw);
        assert_eq!(rec.tier, HardwareTier::Tier2Mid);
        assert!(rec.java_summary.has_java_21);
        assert!(rec.java_summary.has_java_17);

        let fabric_preset = rec
            .recommended_presets
            .iter()
            .find(|p| p.loader == LoaderKind::Fabric)
            .expect("Tier 2 should recommend Fabric preset");
        assert!(fabric_preset
            .optimization_mods
            .contains(&"Lithium".to_string()));
        assert!(fabric_preset
            .optimization_mods
            .contains(&"FerriteCore".to_string()));
        assert_eq!(fabric_preset.recommended_xmx_mb, 2816); // 3840 - 1024
        assert!(rec.warnings.is_empty());
    }

    #[test]
    fn test_rpi_5_8gb_tier3_profile() {
        let env = MockSystemEnv {
            model: Some("Raspberry Pi 5 Model B Rev 1.0".to_string()),
            arch: "aarch64".to_string(),
            cpu_brand: "ARM Cortex-A76".to_string(),
            cores: 4,
            total_ram_mb: 8064,
            available_ram_mb: 7500,
            swap_mb: 2048,
            storage: Some(StorageInfo {
                mount_point: PathBuf::from("/"),
                total_gb: 256.0,
                available_gb: 200.0,
                storage_type: StorageType::SsdOrNvme,
            }),
            java_outputs: vec![(
                PathBuf::from("/usr/lib/jvm/java-21-temurin/bin/java"),
                "openjdk version \"21.0.6\" 2025-01-21\nEclipse Temurin 64-Bit Server VM"
                    .to_string(),
            )],
        };

        let hw = probe_hardware(&env, Path::new("/home/pi/.local/share/minepi"));
        assert!(hw.is_sbc);

        let rec = recommend_for_hardware(hw);
        assert_eq!(rec.tier, HardwareTier::Tier3High);
        assert!(rec
            .recommended_presets
            .iter()
            .any(|p| p.loader == LoaderKind::NeoForge));
        assert!(rec
            .recommended_presets
            .iter()
            .all(|p| (4096..=6144).contains(&p.recommended_xmx_mb)));
        assert!(rec.warnings.is_empty());
    }
}
