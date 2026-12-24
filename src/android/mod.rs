//! Patching and connecting native Android games. Everything except the UI
//! also builds on desktop, where the tests run.
pub mod axml;
#[cfg(target_os = "android")]
pub mod bubble;
#[path = "apk_inspector.rs"]
pub mod inspector;
pub mod jobs;
#[path = "apk_patch.rs"]
pub mod patch;
