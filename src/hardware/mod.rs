//! Hardware profiling and recommendation engine.

pub mod probe;
pub mod recommend;

pub use probe::{
    probe_hardware, HardwareProbeError, HardwareReport, JavaInstallation, LinuxSystemEnv,
    StorageInfo, StorageType, SystemEnv,
};
pub use recommend::{
    available_minecraft_versions, build_version_info, calculate_recommended_xmx_mb, classify_tier,
    fetch_mojang_release_versions, recommend_for_hardware, HardwareTier, JavaCompatibilitySummary,
    LoaderKind, MinecraftVersionInfo, RecommendationReport, ServerPreset,
};
