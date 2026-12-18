//! Backend -> UI events without a UI toolkit.
//!
//! The Tauri app forwards them to `AppHandle::emit` / `emit_to`; the native app turns them into
//! `winit` user events (a redraw request for `glass:frame`).

use std::sync::Arc;

pub trait EventSink: Send + Sync + 'static {
    /// To every listener.
    fn emit(&self, event: &str, payload: serde_json::Value);
    /// To one consumer: a window label in the Tauri app (`dock`, `settings`, `dock-1`…).
    fn emit_to(&self, target: &str, event: &str, payload: serde_json::Value);
}

pub type Sink = Arc<dyn EventSink>;

/// Drops everything (tests, tools that only read state).
pub struct NullSink;

impl EventSink for NullSink {
    fn emit(&self, _: &str, _: serde_json::Value) {}
    fn emit_to(&self, _: &str, _: &str, _: serde_json::Value) {}
}
