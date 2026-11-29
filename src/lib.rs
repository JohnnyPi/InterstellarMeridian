//! Shared production library boundary for Interstellar Meridian.

pub mod application;
pub mod clock;
pub mod content;
pub mod fixture;
pub mod identity;
pub mod randomness;
pub mod simulation;
pub mod snapshot;
pub mod spatial;

pub const BOOTSTRAP_MESSAGE: &str = "Interstellar Meridian | T4.6 snapshot ready";
