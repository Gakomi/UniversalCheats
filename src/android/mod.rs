//! Patching and connecting native Android games: on the phone itself, and from a
//! computer that the phone is connected to.
#[cfg(not(target_os = "android"))]
pub mod adb;
pub mod axml;
#[cfg(target_os = "android")]
pub mod bubble;
#[cfg(not(target_os = "android"))]
pub mod copies;
#[path = "apk_inspector.rs"]
pub mod inspector;
pub mod jobs;
#[cfg(not(target_os = "android"))]
pub mod link;
#[path = "apk_patch.rs"]
pub mod patch;
#[cfg(not(target_os = "android"))]
pub mod signer;
#[cfg(not(target_os = "android"))]
pub mod strategy;
