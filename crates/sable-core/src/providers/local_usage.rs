//! Read-only counters for Codex and Claude Code. No shell, credentials, remote paths or persistent index.
//! Log records may include private text. Only usage fields are deserialized. IDs are hashed in memory.
use crate::host::HostRef;
use chrono::{DateTime, Local, NaiveDate};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, hash_map::DefaultHasher},
    fs::{self, File, Metadata},
    hash::{Hash, Hasher},
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom},
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{
        OnceLock,
        mpsc::{self, SyncSender},
    },
    time::{Duration, SystemTime},
};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Hash)]
#[serde(default)]
struct Raw {
    input_tokens: u64,
    output_tokens: u64,
    cached_input_tokens: u64,
    cache_read_input_tokens: u64,
    cache_creation_input_tokens: u64,
}
#[derive(Debug, Default, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct Tokens {
    input: u64,
    output: u64,
    cache_read: u64,
    cache_write: u64,
    total: u64,
}
impl Tokens {
    fn from_raw(v: Raw, codex: bool) -> Self {
        // Codex includes cache hits in input and reasoning in output. Claude reports cache separately.
        let (input, cache_read, cache_write) = if codex {
            let cached = v.cached_input_tokens.min(v.input_tokens);
            (v.input_tokens - cached, cached, 0)
        } else {
            (v.input_tokens, v.cache_read_input_tokens, v.cache_creation_input_tokens)
        };
        let output = v.output_tokens;
        Self {
            input,
            output,
            cache_read,
            cache_write,
            total: input
                .saturating_add(output)
                .saturating_add(cache_read)
                .saturating_add(cache_write),
        }
    }
    fn add(&mut self, b: Self) {
        self.input = self.input.saturating_add(b.input);
        self.output = self.output.saturating_add(b.output);
        self.cache_read = self.cache_read.saturating_add(b.cache_read);
        self.cache_write = self.cache_write.saturating_add(b.cache_write);
        self.total = self.total.saturating_add(b.total);
    }
}
#[derive(Deserialize)]
struct Event<'a> {
    timestamp: &'a str,
    #[serde(rename = "type")]
    kind: &'a str,
    #[serde(borrow)]
    payload: Option<Payload<'a>>,
    #[serde(borrow)]
    message: Option<Message<'a>>,
    #[serde(rename = "requestId")]
    request_id: Option<&'a str>,
}
#[derive(Deserialize)]
struct Message<'a> {
    id: Option<&'a str>,
    usage: Option<Raw>,
}
#[derive(Deserialize)]
struct Payload<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
    info: Option<Info>,
    #[serde(borrow)]
    rate_limits: Option<Limits<'a>>,
}
#[derive(Deserialize)]
struct Info {
    total_token_usage: Option<Raw>,
    last_token_usage: Option<Raw>,
}
#[derive(Deserialize)]
struct Limits<'a> {
    limit_id: Option<&'a str>,
    primary: Option<Window>,
    secondary: Option<Window>,
}
#[derive(Deserialize)]
struct Window {
    used_percent: Option<f64>,
    window_minutes: Option<u64>,
    resets_at: Option<i64>,
}
#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
struct Quota {
    percent: f64,
    minutes: u64,
    reset_at: i64,
    as_of: i64,
}
#[derive(Clone, Copy)]
struct Record {
    day: NaiveDate,
    at: i64,
    tokens: Tokens,
}
#[derive(Default)]
struct Index {
    offset: u64,
    length: u64,
    modified: Option<SystemTime>,
    created: Option<SystemTime>,
    cumulative: Option<Raw>,
    records: HashMap<u64, Record>,
    quota: Option<Quota>,
    partial: bool,
}
fn digest(v: impl Hash) -> u64 {
    let mut h = DefaultHasher::new();
    v.hash(&mut h);
    h.finish()
}
fn prefer(slot: &mut Record, r: Record) {
    // Claude can stream several records for the same message. Keep one complete usage vector.
    if (r.tokens.total, r.at) > (slot.tokens.total, slot.at) {
        *slot = r;
    }
}
impl Index {
    fn parse(&mut self, line: &[u8], codex: bool, since: NaiveDate) {
        // Filter on the outer envelope before walking any chat content.
        let prefix = String::from_utf8_lossy(&line[..line.len().min(768)]);
        if codex {
            if !prefix.contains("\"event_msg\"") || !prefix.contains("\"token_count\"") {
                return;
            }
        } else if !prefix.contains("\"assistant\"") {
            return;
        }
        let Ok(event) = serde_json::from_slice::<Event<'_>>(line) else {
            if codex || prefix.contains("\"usage\"") {
                self.partial = true;
            }
            return;
        };
        let Ok(ts) = DateTime::parse_from_rfc3339(event.timestamp) else {
            return;
        };
        let at = ts.timestamp_millis();
        let day = ts.with_timezone(&Local).date_naive();
        let (key, raw) = if codex {
            if event.kind != "event_msg" {
                return;
            }
            let Some(payload) = event.payload.filter(|p| p.kind == "token_count") else {
                return;
            };
            if let Some(limits) = payload
                .rate_limits
                .filter(|x| matches!(x.limit_id, None | Some("codex")))
            {
                for w in [limits.primary, limits.secondary].into_iter().flatten() {
                    let (Some(percent), Some(minutes), Some(reset_at)) = (
                        w.used_percent,
                        w.window_minutes,
                        w.resets_at.and_then(|v| v.checked_mul(1000)),
                    ) else {
                        continue;
                    };
                    if !(0.0..=100.0).contains(&percent) || !matches!(minutes, 300 | 10080) || reset_at <= at {
                        continue;
                    }
                    let q = Quota {
                        percent,
                        minutes,
                        reset_at,
                        as_of: at,
                    };
                    if self.quota.is_none_or(|old| (at, minutes) > (old.as_of, old.minutes)) {
                        self.quota = Some(q)
                    }
                }
            }
            let Some(info) = payload.info else { return };
            let previous = self.cumulative;
            if let Some(total) = info.total_token_usage {
                if previous == Some(total) {
                    return;
                }
                self.cumulative = Some(total);
            }
            let raw = match (info.last_token_usage, info.total_token_usage, previous) {
                (Some(last), _, _) => last,
                (None, Some(now), Some(old))
                    if now.input_tokens >= old.input_tokens && now.output_tokens >= old.output_tokens =>
                {
                    Raw {
                        input_tokens: now.input_tokens - old.input_tokens,
                        output_tokens: now.output_tokens - old.output_tokens,
                        cached_input_tokens: now.cached_input_tokens.saturating_sub(old.cached_input_tokens),
                        ..Raw::default()
                    }
                }
                (None, Some(now), _) => now,
                _ => return,
            };
            (digest((at, info.total_token_usage, raw)), raw)
        } else {
            if event.kind != "assistant" {
                return;
            }
            let Some(msg) = event.message else { return };
            let Some(raw) = msg.usage else { return };
            let key = match (msg.id, event.request_id) {
                (Some(id), req) => digest((id, req)),
                (None, Some(req)) => digest(req),
                _ => digest((at, raw)),
            };
            (key, raw)
        };
        if day < since {
            return;
        }
        let tokens = Tokens::from_raw(raw, codex);
        if tokens.total == 0 {
            return;
        }
        let r = Record { day, at, tokens };
        prefer(self.records.entry(key).or_insert(r), r);
    }

    fn update(
        &mut self,
        path: &Path,
        meta: &Metadata,
        codex: bool,
        since: NaiveDate,
        enabled: &impl Fn() -> bool,
    ) -> io::Result<()> {
        let (len, changed, born) = (meta.len(), meta.modified().ok(), meta.created().ok());
        if self.created == born && self.length == len && changed.is_some() && self.modified == changed {
            return Ok(());
        }
        if self.created != born || len <= self.length {
            *self = Self::default()
        }
        // Read only complete lines up to this snapshot's EOF. A concurrent partial write is retried next tick.
        let mut f = File::open(path)?;
        f.seek(SeekFrom::Start(self.offset))?;
        let mut reader = BufReader::with_capacity(256 * 1024, f.take(len - self.offset));
        const MAX: u64 = 4 * 1024 * 1024;
        let mut line = Vec::with_capacity(8192);
        let mut check = self.offset;
        while self.offset < len {
            if self.offset >= check {
                if !enabled() {
                    return Err(io::ErrorKind::Interrupted.into());
                }
                check = self.offset + 16 * 1024 * 1024;
            }
            line.clear();
            let mut n = reader.by_ref().take(MAX).read_until(b'\n', &mut line)?;
            if !line.ends_with(b"\n") {
                if n as u64 != MAX {
                    break;
                }
                let skipped = reader.skip_until(b'\n')?;
                if skipped == 0
                    || (self.offset + (n + skipped) as u64 == len && {
                        let mut tail = File::open(path)?;
                        tail.seek(SeekFrom::Start(len - 1))?;
                        let mut byte = [0u8];
                        tail.read_exact(&mut byte)?;
                        byte[0] != b'\n'
                    })
                {
                    break;
                }
                n += skipped;
                let prefix = String::from_utf8_lossy(&line[..768]);
                if prefix.contains(if codex { "\"token_count\"" } else { "\"assistant\"" }) {
                    self.partial = true
                }
            } else {
                self.parse(&line, codex, since)
            }
            self.offset += n as u64;
        }
        self.length = len;
        self.modified = changed;
        self.created = born;
        Ok(())
    }
}

#[derive(Default)]
struct Logs {
    files: HashMap<PathBuf, Index>,
}

fn collect(root: &Path, codex: bool, depth: usize, out: &mut Vec<(PathBuf, Metadata)>, partial: &mut bool) {
    let Ok(entries) = fs::read_dir(root) else {
        *partial = true;
        return;
    };
    for entry in entries {
        let Ok(entry) = entry else {
            *partial = true;
            continue;
        };
        let Ok(meta) = entry.metadata() else {
            *partial = true;
            continue;
        };
        // Skip reparse points, offline files and cloud placeholders before opening them.
        if meta.file_attributes() & (0x400 | 0x1000 | 0x40000 | 0x400000) != 0 {
            *partial = true;
            continue;
        }
        let p = entry.path();
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if meta.is_dir() && depth < 3 {
            if codex && !name.bytes().all(|b| b.is_ascii_digit()) {
                continue;
            }
            if !codex && depth == 2 && name != "subagents" {
                continue;
            }
            collect(&p, codex, depth + 1, out, partial)
        } else if meta.is_file()
            && name.ends_with(".jsonl")
            && (if codex {
                name.starts_with("rollout-")
            } else {
                matches!(depth, 1 | 3)
            })
        {
            out.push((p, meta));
        }
    }
}
impl Logs {
    fn snapshot(&mut self, codex: bool, enabled: &impl Fn() -> bool) -> Value {
        use crate::win32::app_search::local_disk_path;
        let now = Local::now();
        let today = now.date_naive();
        let since = today - chrono::Duration::days(6);
        let mut partial = false;
        let mut files = Vec::new();
        let base = std::env::var_os("USERPROFILE").map(PathBuf::from);
        if let Some(mut root) = base.filter(|p| p.to_str().is_some_and(local_disk_path)) {
            for part in if codex {
                [".codex", "sessions"]
            } else {
                [".claude", "projects"]
            } {
                root.push(part);
                if !root.to_str().is_some_and(local_disk_path) {
                    partial = !matches!(root.symlink_metadata(),Err(e) if e.kind()==io::ErrorKind::NotFound);
                    break;
                }
                if part == "sessions" || part == "projects" {
                    collect(&root, codex, 0, &mut files, &mut partial)
                }
            }
        } else {
            partial = true
        }
        let mut current = HashMap::new();
        let mut unique = HashMap::new();
        let mut quota: Option<Quota> = None;
        for (path, meta) in files {
            if meta
                .modified()
                .is_ok_and(|m| DateTime::<Local>::from(m).date_naive() < since)
            {
                continue;
            }
            if !enabled() {
                return Value::Null;
            }
            let mut index = self.files.remove(&path).unwrap_or_default();
            if index.update(&path, &meta, codex, since, enabled).is_err() {
                partial = true
            }
            partial |= index.partial;
            index.records.retain(|_, r| r.day >= since);
            for (&k, &r) in &index.records {
                if r.day <= today {
                    prefer(unique.entry(k).or_insert(r), r)
                }
            }
            if let Some(q) = index
                .quota
                .filter(|q| q.reset_at > now.timestamp_millis() && q.as_of <= now.timestamp_millis())
            {
                if quota.is_none_or(|old| (q.as_of, q.minutes) > (old.as_of, old.minutes)) {
                    quota = Some(q)
                }
            }
            current.insert(path, index);
        }
        self.files = current;
        let (mut daily, mut week) = (Tokens::default(), Tokens::default());
        let mut last: Option<i64> = None;
        for r in unique.values() {
            if r.day == today {
                daily.add(r.tokens)
            }
            week.add(r.tokens);
            last = last.max(Some(r.at));
        }
        json!({"local":true,"source":if codex{"Codex"}else{"Claude Code"},
            "today":daily,"week":week,"lastAt":last,"partial":partial,"quota":quota})
    }
}

/// A single worker owns the index. Rapid clicks coalesce into at most one pending scan.
pub(super) fn refresh(app: &HostRef) {
    static WORK: OnceLock<SyncSender<()>> = OnceLock::new();
    let sender = WORK.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel(1);
        let host = app.clone();
        let _ = std::thread::Builder::new()
            .name("sable-dock-local-usage".into())
            .spawn(move || {
                let enabled = || host.settings().providers.read_local_usage;
                let mut sources = [("claude", Logs::default()), ("chatgpt", Logs::default())];
                loop {
                    if let Err(mpsc::RecvTimeoutError::Disconnected) = rx.recv_timeout(Duration::from_secs(60)) {
                        break;
                    }
                    for (id, logs) in &mut sources {
                        let data = if enabled() {
                            logs.snapshot(*id == "chatgpt", &enabled)
                        } else {
                            Value::Null
                        };
                        let (status, data) = if enabled() && !data.is_null() {
                            ("ok", data)
                        } else {
                            logs.files.clear();
                            ("unconfigured", Value::Null)
                        };
                        host.emit(
                            "provider:update",
                            json!({"id":*id,"status":status,"data":data,
                        "error":null,"fetchedAt":Local::now().timestamp_millis()}),
                        );
                    }
                }
            });
        tx
    });
    let _ = sender.try_send(());
}

#[cfg(test)]
mod tests {
    use super::*;
    const A: &str = r#"{"timestamp":"2026-10-01T15:30:09Z","type":"assistant","requestId":"req","message":{"id":"msg","usage":{"input_tokens":7,"output_tokens":3,"cache_read_input_tokens":20,"cache_creation_input_tokens":6},"content":"private"}}"#;
    const C: &str = r#"{"timestamp":"2026-10-01T15:30:09Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":200,"output_tokens":14},"last_token_usage":{"input_tokens":100,"cached_input_tokens":75,"output_tokens":9,"reasoning_output_tokens":4}},"rate_limits":{"limit_id":"codex","primary":{"used_percent":13.5,"window_minutes":10080,"resets_at":1791334000}}}}"#;
    fn past() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 9, 26).unwrap()
    }
    #[test]
    fn deduplicates_cache_and_streamed_replies() {
        let mut i = Index::default();
        i.parse(A.as_bytes(), false, past());
        i.parse(A.replace("tokens\":3", "tokens\":6").as_bytes(), false, past());
        assert_eq!(i.records.len(), 1);
        assert_eq!(i.records.values().next().unwrap().tokens.total, 39);
        let mut i = Index::default();
        i.parse(C.as_bytes(), true, past());
        i.parse(C.replace("30:09", "30:22").as_bytes(), true, past());
        assert_eq!(i.records.len(), 1);
        assert_eq!(
            i.records.values().next().unwrap().tokens,
            Tokens {
                input: 25,
                cache_read: 75,
                output: 9,
                cache_write: 0,
                total: 109
            }
        );
        assert_eq!(i.quota.unwrap().percent, 13.5);
        assert_eq!(i.quota.unwrap().reset_at, 1791334000000);
    }
    #[test]
    fn ignores_other_messages_and_old_records() {
        let mut i = Index::default();
        i.parse(
            A.replace("\"type\":\"assistant\"", "\"type\":\"user\"").as_bytes(),
            false,
            past(),
        );
        i.parse(C.as_bytes(), true, past() + chrono::Duration::days(10));
        assert!(i.records.is_empty());
    }
    #[test]
    fn append_partial_line_and_truncation() {
        use std::io::Write;
        let p = std::env::temp_dir().join(format!(
            "sable-dock-test-{}-{}.jsonl",
            std::process::id(),
            Local::now().timestamp_micros()
        ));
        let mut f = File::create_new(&p).unwrap();
        write!(f, "{A}").unwrap();
        let mut i = Index::default();
        let update = |i: &mut Index| i.update(&p, &p.metadata().unwrap(), false, past(), &|| true).unwrap();
        update(&mut i);
        assert!(i.records.is_empty());
        writeln!(f).unwrap();
        update(&mut i);
        update(&mut i);
        assert_eq!(i.records.len(), 1);
        drop(f);
        fs::write(&p, b"{}\n").unwrap();
        update(&mut i);
        assert!(i.records.is_empty());
        fs::remove_file(p).unwrap();
    }
    #[test]
    #[ignore = "Reads local user logs only when explicitly run"]
    fn local_usage_live_check() {
        for codex in [false, true] {
            let mut logs = Logs::default();
            for _ in 0..2 {
                let start = std::time::Instant::now();
                let data = logs.snapshot(codex, &|| true);
                println!(
                    "{} files {} ms {} today {} week {} partial {} quota available {}",
                    logs.files.len(),
                    start.elapsed().as_millis(),
                    data["source"],
                    data["today"]["total"],
                    data["week"]["total"],
                    data["partial"],
                    data["quota"].is_object()
                );
                assert!(data["week"]["total"].as_u64().unwrap() >= data["today"]["total"].as_u64().unwrap());
            }
        }
    }
}
