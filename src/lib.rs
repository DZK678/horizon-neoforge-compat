//! Bounded NeoForge 21.1.248 (MC 1.21.1 / protocol 767) compatibility infrastructure
//! and reusable mod-adapter contract (`GOAL.md` Steps 1–30).
//! All byte slices are payload bodies (no channel, packet ID, compression or framing).
#![forbid(unsafe_code)]
pub mod adapter;
pub mod blocks;
pub mod codec;
pub mod component;
pub mod config_files;
pub mod content_transaction;
pub mod data_maps;
pub mod entities;
pub mod extensible_enums;
pub mod extension;
pub mod feature_flags;
pub mod items;
pub mod launcher;
pub mod loader;
pub mod modded;
pub mod negotiation;
pub mod plug;
pub mod recipes_tags;
pub mod registry;
pub mod registry_sync;
pub mod resource_semantics;
pub mod session;
pub mod setup_failure;
pub mod split;
pub mod task_order;

pub const MINECRAFT: &str = "1.21.1";
pub const PROTOCOL: i32 = 767;
pub const NEOFORGE: &str = "21.1.248";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Limit(&'static str),
    Truncated,
    VarInt,
    Utf8,
    Identifier(String),
    Trailing,
    Duplicate(String),
    Invalid(&'static str),
    UnsupportedTask(String),
    /// A structurally decoded setup failure; inspect Loader::setup_failure.
    SetupFailed,
    UnsupportedBaseline {
        minecraft: String,
        protocol: i32,
        loader: String,
    },
    State(&'static str),
    Missing(String),
    Handler(String),
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "NeoForge compatibility milestone: {self:?}")
    }
}
impl std::error::Error for Error {}
pub type Result<T> = std::result::Result<T, Error>;

/// Exact source-audited baseline only; no wildcard allowlist for auto-updated 21.1.x servers.
pub fn check_baseline(minecraft: &str, protocol: i32, loader: &str) -> Result<()> {
    if (minecraft, protocol, loader) == (MINECRAFT, PROTOCOL, NEOFORGE) {
        Ok(())
    } else {
        Err(Error::UnsupportedBaseline {
            minecraft: minecraft.into(),
            protocol,
            loader: loader.into(),
        })
    }
}
