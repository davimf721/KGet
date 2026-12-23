//! Where the TUI gets jobs and events from, and where it sends commands.
//!
//! The layer lives in the library ([`kget::source`]) so the desktop app and
//! other frontends share it; the TUI re-exports it under its old path.

pub use kget::source::{DaemonSource, JobSource, LocalSource};
