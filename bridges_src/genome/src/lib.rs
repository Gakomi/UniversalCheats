//! The bridge inside games of the Genome Engine: Risen 1 to 3, ELEX and ELEX II.
//!
//! The game loads it as version.dll. The engine describes its own classes, so
//! values are found by name and changed through the engine's own setters.
mod bridge;
#[cfg(windows)]
#[cfg(target_pointer_width = "64")]
mod classic;
#[cfg(windows)]
mod engine;
#[cfg(any(windows, test))]
mod find;
#[cfg(windows)]
mod host;
#[cfg(any(windows, test))]
mod mailbox;
#[cfg(windows)]
mod memory;
#[cfg(windows)]
mod proxy;
#[cfg(windows)]
mod runtime;
