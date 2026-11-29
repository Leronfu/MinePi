//! Prism Launcher zip import and client-only mod filtering.

pub mod client_filter;
pub mod prism;

pub use client_filter::{
    fetch_modrinth_unsupported_hashes, filter_prism_mods, FilterReason, ModFilterItem,
};
pub use prism::{
    extract_prism_to_server, inspect_prism_zip, ImporterError, PrismArchiveAnalysis, PrismModEntry,
};

#[derive(Debug, Clone, Default)]
pub struct PrismInstanceInfo {
    pub name: String,
    pub mc_version: String,
    pub loader: String,
}
