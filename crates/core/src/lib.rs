//! # dogubako-core
//!
//! The shared foundation of Dogubako: declarative tool specifications, the
//! registry, parameter validation, JSON-schema generation, dependency and
//! model management, security policies and the safe execution engine.
//!
//! Every interface — desktop app, web UI, CLI, HTTP API and MCP — runs tools
//! through [`engine::Engine::run`], so validation and authorization are
//! enforced in exactly one place.

pub mod aliases;
#[cfg(not(target_os = "wasi"))]
pub mod deps;
#[cfg(not(target_os = "wasi"))]
pub mod engine;
#[cfg(not(target_os = "wasi"))]
pub mod engines;
pub mod error;
#[cfg(not(target_os = "wasi"))]
pub mod extensions;
#[cfg(not(target_os = "wasi"))]
pub mod llm;
#[cfg(not(target_os = "wasi"))]
pub mod manifest;
#[cfg(not(target_os = "wasi"))]
mod manifest_http;
#[cfg(not(target_os = "wasi"))]
pub mod models;
#[cfg(not(target_os = "wasi"))]
pub mod net;
#[cfg(not(target_os = "wasi"))]
pub mod packs;
pub mod params;
#[cfg(not(target_os = "wasi"))]
pub mod paths;
pub mod policy;
#[cfg(not(target_os = "wasi"))]
pub mod process;
#[cfg(not(target_os = "wasi"))]
pub mod registry;
#[cfg(not(target_os = "wasi"))]
pub mod schema;
pub mod spec;
#[cfg(not(target_os = "wasi"))]
pub mod store;
#[cfg(not(target_os = "wasi"))]
pub mod testing;
pub mod tool;
pub mod util;
#[cfg(target_os = "wasi")]
pub mod wasm_poppler;

/// Everything a tool implementation usually needs.
pub mod prelude {
    pub use crate::error::{Context, ToolError, ToolResult};
    pub use crate::params::{InputFile, Params};
    pub use crate::spec::{
        Category, Execution, OutputKind, ParamSpec, PathKind, Permission, Platform, Requirement,
        ToolSpec,
    };
    pub use crate::tool::{
        async_tool, checked_tool, sync_tool, Artifact, Environment, Tool, ToolContext, ToolOutput,
    };
    pub use crate::util::{human_size, suffixed, with_extension};
    pub use serde_json::{json, Value};
    pub use std::sync::Arc;
}
