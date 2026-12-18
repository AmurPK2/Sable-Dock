//! Local events and previously cached timetables only. Online widgets never receive tokens.
use crate::host::HostRef;
use serde_json::{Value, json};
type R<T> = Result<T, String>;
pub const PROVIDERS: &[&str] = &[
    "claude",
    "chatgpt",
    "gemini",
    "antigravity",
    "grok",
    "deepseek",
    "glm",
    "stripe",
    "polar",
    "dodo",
    "datafast",
    "gmail",
    "x",
    "youtube",
    "instagram",
    "tiktok",
    "github",
    "leetcode",
    "api_counter",
    "weather",
    "calendar",
    "prayer",
];

const LOCAL_EVENTS_KEY: &str = "calendar_local_events";

/// Events added from the calendar flyout's quick-add bar (kept in SQLite, merged into every feed).
pub fn local_events(db: &crate::storage::db::Db) -> Vec<Value> {
    db.kv_get(LOCAL_EVENTS_KEY)
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_local_events(db: &crate::storage::db::Db, events: &[Value]) -> R<()> {
    let json = serde_json::to_string(events).map_err(|e| e.to_string())?;
    db.kv_set(LOCAL_EVENTS_KEY, &json).map_err(|e| e.to_string())
}

/// Quick-add from the calendar flyout: validates and stores a local event (refresh the `calendar` provider after).
pub fn add_local_event(db: &crate::storage::db::Db, title: &str, start: &str, end: &str) -> R<()> {
    let title = title.trim();
    if title.is_empty() || title.chars().count() > 200 {
        return Err("invalid event title".into());
    }
    let parse = |s: &str| chrono::DateTime::parse_from_rfc3339(s).map_err(|_| format!("invalid date '{s}'"));
    let (from, to) = (parse(start)?, parse(end)?);
    if to <= from {
        return Err("the event must end after it starts".into());
    }
    let mut events = local_events(db);
    events.push(json!({
        "uid": format!("local-{}", chrono::Utc::now().timestamp_millis()),
        "title": title,
        "start": from.to_rfc3339(),
        "end": to.to_rfc3339(),
        "allDay": false,
        "location": null,
        "url": null,
        "calendar": "Sable Dock",
    }));
    // Past events are pruned so the list stays small.
    let cutoff = chrono::Utc::now() - chrono::Duration::days(30);
    events.retain(|e| {
        e["end"]
            .as_str()
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
            .is_some_and(|d| d > cutoff)
    });
    save_local_events(db, &events)
}

pub fn delete_local_event(db: &crate::storage::db::Db, uid: &str) -> R<()> {
    let mut events = local_events(db);
    events.retain(|e| e["uid"].as_str() != Some(uid));
    save_local_events(db, &events)
}

fn publish(app: &HostRef, id: &str) {
    let data = match id {
        "calendar" => Some(json!({"events":local_events(app.db())})),
        "prayer" => super::prayer_times::local(app.db(), &app.settings().prayer),
        _ => None,
    };
    let (status, error) = if data.is_some() {
        ("ok", None)
    } else {
        (
            "unconfigured",
            Some("Offline edition. Online accounts and live data are disabled."),
        )
    };
    app.emit(
        "provider:update",
        json!({"id":id,"status":status,"data":data,
        "error":error,"fetchedAt":chrono::Utc::now().timestamp_millis()}),
    );
}

pub async fn retry(app: &HostRef, id: &str) {
    if matches!(id, "claude" | "chatgpt") {
        super::local_usage::refresh(app);
    } else {
        publish(app, id);
    }
}

pub async fn refresh_all(app: &HostRef) {
    super::local_usage::refresh(app);
    for &id in PROVIDERS {
        if !matches!(id, "claude" | "chatgpt") {
            publish(app, id);
        }
    }
}

pub async fn run(app: HostRef) {
    refresh_all(&app).await;
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(900)).await;
        publish(&app, "calendar");
        publish(&app, "prayer");
    }
}
