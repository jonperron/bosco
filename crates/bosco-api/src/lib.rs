//! Bosco HTTP API (axum): lot R4 of the Rust backend migration.

pub mod app;
pub mod auth;
pub mod body;
pub mod config;
pub mod error;
pub mod gdpr;
pub mod health;
pub mod jobs;
pub mod logging;
pub mod manager_keys;
pub mod modules;
pub mod openapi;
pub mod people;
pub mod people_import;
pub mod public_modules;
pub mod serve;
pub mod session;
pub mod teams;
pub mod trusted_proxies;
