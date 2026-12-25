//! The application itself, without an interface: [`ChatManager`] holds the
//! conversations, contacts, sessions and transfers, [`party_manager`] the
//! communities, and the rest saves them. The desktop app (`p2pem-desktop`) and
//! the terminal client (`p2pem-classic`) both drive this crate; nothing here
//! knows how a screen is drawn.

// So `crate::types`, `crate::util`, the constants etc. resolve here.
pub(crate) use messenger_core::*;

pub mod chat_manager;
pub(crate) mod history_blocks;
pub mod logbuf;
pub mod party_manager;
pub mod persistence;
pub mod saved_parties;
pub mod support;

pub use chat_manager::*;
pub use persistence::*;
