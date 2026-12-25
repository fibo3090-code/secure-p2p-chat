//! The ratatui terminal interface over [`messenger_app`], the application core
//! it shares with the desktop app (`p2pem-desktop`).

// Re-exported so `crate::types`, `crate::util`, the constants etc. resolve here
// and in the integration tests.
pub use messenger_core::*;

pub mod colorgrid;
pub mod tui;
