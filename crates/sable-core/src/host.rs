//! What a backend service needs from the app that runs it: the database, the live settings and an event sink.
//!
//! The Tauri app implements it over its managed `AppState`; the native app over its own `NativeHost`. Services that
//! used to take a Tauri `AppHandle` (clipboard pins, screen time, the API poller, account sign-in) take a `HostRef`.

use std::sync::Arc;

use crate::events::EventSink;
use crate::storage::db::Db;
use crate::storage::settings::Settings;

pub trait Host: EventSink {
    fn db(&self) -> &Db;
    /// A copy of the settings as they are now.
    fn settings(&self) -> Settings;
    /// Replace the settings in memory (the caller saves them to the db when it should persist).
    fn set_settings(&self, settings: Settings);
}

pub type HostRef = Arc<dyn Host>;

/// A host for tools and the native app: one connection, settings in memory, events to a sink.
pub struct SimpleHost {
    pub db: Db,
    pub settings: parking_lot::RwLock<Settings>,
    pub sink: crate::events::Sink,
}

impl EventSink for SimpleHost {
    fn emit(&self, event: &str, payload: serde_json::Value) {
        self.sink.emit(event, payload);
    }
    fn emit_to(&self, target: &str, event: &str, payload: serde_json::Value) {
        self.sink.emit_to(target, event, payload);
    }
}

impl Host for SimpleHost {
    fn db(&self) -> &Db {
        &self.db
    }
    fn settings(&self) -> Settings {
        self.settings.read().clone()
    }
    fn set_settings(&self, settings: Settings) {
        *self.settings.write() = settings;
    }
}
