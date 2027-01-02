#[cfg(all(target_os = "macos", not(target_arch = "aarch64")))]
compile_error!("airoom requires Apple Silicon on macOS.");

pub mod account_quota;
pub mod api;
pub mod bmad;
pub mod cli;
pub mod cli_protocols;
pub mod config;
pub mod db;
pub mod error;
pub mod feishu;
pub mod git;
pub mod plugins;
pub mod llm;
pub mod media;
pub mod memory;
mod model_catalog;
pub mod models;
pub mod orchestrator;
pub mod runtime;
pub mod skills;
pub mod tools;
pub mod updater;
pub mod web;
