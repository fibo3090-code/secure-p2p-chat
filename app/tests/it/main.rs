//! The application's integration suite, as **one** test binary.
//!
//! Every file directly under `tests/` is its own crate, linked against the
//! whole dependency tree. One binary links once and shares `common`.
//!
//! Isolation is not lost: CI runs `cargo nextest`, which starts a process per
//! test regardless of how tests are grouped into binaries.

mod common;

mod contacts;
mod file_transfer;
mod manager;
mod party;
mod peer_names;
mod persistence;
mod probes;
mod reconnect;
