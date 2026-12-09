//! Shared building blocks: configuration and logging.

pub mod config;
pub mod telemetry;

pub use config::{AppConfig, ProcessingMode, QueueWakeup};
