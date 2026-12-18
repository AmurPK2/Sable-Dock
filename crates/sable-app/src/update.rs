//! Offline build identifier. No update client is linked.
pub const VERSION: &str = concat!(env!("CARGO_PKG_VERSION"), " Offline");
