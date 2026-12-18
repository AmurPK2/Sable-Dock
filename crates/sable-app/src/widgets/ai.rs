//! ChatGPT and Claude show tokens from local coding sessions. Other providers retain their tier view.

use chrono::{DateTime, Datelike, Local, TimeZone};
use sable_core::automations::burn;
use sable_core::i18n::Lang;
use sable_render::{Quad, Rgba};
use serde_json::Value;

use super::data::{list, num, text};
use super::provider::{self, Mark, parts};
use super::ui::{AMBER, RED, Ui, glyph};
use super::{Act, Cx, DockWidget, Need, Span, brand, format};
use crate::ui::paint::Align;
use crate::ui::theme::{rgba, with_alpha};

const GREEN: Rgba = rgba(0x22, 0xC5, 0x5E, 1.0);
const CORAL: Rgba = rgba(0xEF, 0x44, 0x44, 1.0);

/// An AI provider's id and display name (`accounts::AI_PROVIDERS`).
pub fn provider(id: &str) -> Option<(&'static str, &'static str)> {
    sable_core::providers::accounts::ai(id).map(|p| (p.id, p.name))
}

pub fn make(id: &str) -> Option<Box<dyn DockWidget>> {
    let (id, name) = provider(id)?;
    Some(Box::new(AiUsage { id, name, history: Vec::new() }))
}

/// One usage tier as the provider reports it (`UsageTier`).
struct Tier<'a> {
    key: &'a str,
    label: &'a str,
    percent: f64,
    /// The provider sent no figure for it: « -- », never « 0 % ».
    missing: bool,
    /// Unix ms of the next reset.
    resets: Option<i64>,
    window_secs: Option<f64>,
}

fn tiers(d: &Value) -> Vec<Tier<'_>> {
    list(d, "tiers")
        .iter()
        .map(|t| Tier {
            key: text(t, "key"),
            label: text(t, "label"),
            percent: num(t, "percent").unwrap_or(0.0),
            missing: t["usageMissing"] == true || num(t, "percent").is_none(),
            resets: DateTime::parse_from_rfc3339(text(t, "resetsAt")).ok().map(|d| d.timestamp_millis()),
            window_secs: num(t, "windowSeconds").filter(|w| *w > 0.0),
        })
        .collect()
}

/// `usageColor`: red from 90 %, amber from 70 %.
fn usage_color(p: f64, base: Rgba) -> Rgba {
    if p >= 90.0 {
        RED
    } else if p >= 70.0 {
        AMBER
    } else {
        base
    }
}

/// Usage runs ahead of the elapsed share of the window by 15 points or more (from 40 %).
fn ahead_of_pace(t: &Tier, now: i64) -> bool {
    let (Some(w), Some(reset)) = (t.window_secs, t.resets) else { return false };
    if t.missing || t.percent < 40.0 {
        return false;
    }
    let elapsed = 1.0 - (reset - now) as f64 / 1000.0 / w;
    elapsed > 0.0 && elapsed <= 1.0 && t.percent - elapsed * 100.0 >= 15.0
}

/// Straight-line burn since the window opened (usage is 0 % at every reset): `sable_core::automations::burn`.
fn projection(t: &Tier, now: i64) -> Option<burn::Projection> {
    if t.missing {
        return None;
    }
    burn::projection(t.percent, t.resets, t.window_secs, now)
}

/// The tier the chart follows: the longest window, the first of equals (Weekly before Opus, like the stable JS sort).
fn chart_tier<'t, 'a>(tiers: &'t [Tier<'a>]) -> Option<&'t Tier<'a>> {
    tiers.iter().filter(|t| !t.missing && t.window_secs.is_some() && t.resets.is_some()).min_by(|a, b| b.window_secs.partial_cmp(&a.window_secs).unwrap_or(std::cmp::Ordering::Equal))
}

/// Known tiers are localized by key; others keep the backend's English label.
fn tier_label<'a>(cx: &Cx, t: &Tier<'a>) -> &'a str {
    sable_core::i18n::ui_dyn(cx.lang, &format!("tier.{}", t.key)).unwrap_or(t.label)
}

/// "Mon 16:05".
fn when(cx: &Cx, ms: i64) -> String {
    let Some(d) = Local.timestamp_millis_opt(ms).single() else { return String::new() };
    let wd = format::weekday_short(cx.lang, d.weekday().num_days_from_monday());
    format!("{} {}", wd.trim_end_matches('.'), format::time(cx.lang, &cx.settings.time_format, &d))
}

fn reset_label(cx: &Cx, t: &Tier, now: i64, long: bool) -> String {
    let Some(reset) = t.resets else { return String::new() };
    let short = format::reset_in(cx.lang, (reset - now) as f64 / 1000.0);
    if !long {
        return short;
    }
    if (reset - now) < 24 * 3_600_000 { cx.tf("ai.resetIn", &[("time", &short)]) } else { when(cx, reset) }
}

struct AiUsage {
    id: &'static str,
    name: &'static str,
    /// (ms, %) samples of the chart tier in its current window.
    history: Vec<(i64, f64)>,
}

impl AiUsage {
    /// One sample per ≥ 10 min, or on any change, kept for the current window only.
    fn record(&mut self, t: &Tier, now: i64) {
        if let Some(p) = projection(t, now) {
            burn::record_history(&mut self.history, t.percent, &p, now);
        }
    }
}

fn percentage(cx: &Cx, t: &Tier) -> String {
    if t.missing { "--".into() } else { format::percent(cx.lang, t.percent) }
}

/// `TierRow`: label, bar, pace warning, reset (or balance), percent.
#[allow(clippy::too_many_arguments)]
fn tier_row(ui: &mut Ui, r: [f32; 4], x: f32, w: f32, cy: f32, t: &Tier, now: i64, long: bool, balance: Option<&str>, base: Rgba) {
    let cx = ui.cx;
    let small = cx.size.small;
    let (muted, faint, text_c) = (cx.theme.muted, cx.theme.faint, cx.theme.text);
    let row = [ui.at(r, x, w), cy - crate::widgets::ls(7.0), w, 14.0];
    ui.label(tier_label(cx, t), small, 400, ui.at(row, 0.0, 44.0), 44.0, cy, Align::Start, muted);
    let pct = percentage(cx, t);
    ui.label_ltr(&pct, small, 700, ui.at(row, w - 34.0, 34.0), 34.0, cy, if cx.rtl { Align::Start } else { Align::End }, text_c);
    let mut end = w - 34.0 - 6.0;
    let pace = ahead_of_pace(t, now);
    let reset = balance.map_or_else(|| reset_label(cx, t, now, long), str::to_string);
    let rw = if reset.is_empty() { 0.0 } else { ui.measure(&reset, small, 400) + 2.0 };
    // A Small / Extra small dock has no room for it beside the 14 px bar (it was drawn under the bar): the
    // flyout still shows it.
    if rw > 0.0 && end - rw - 6.0 - if pace { 14.0 } else { 0.0 } - 50.0 >= 14.0 {
        end -= rw;
        ui.label_ltr(&reset, small, 400, ui.at(row, end, rw), rw, cy, Align::Start, faint);
        end -= 6.0;
    }
    if pace {
        end -= 10.0;
        ui.glyph(glyph::WARNING, 9.0, ui.at(row, end, 10.0) + 5.0, cy, AMBER);
        end -= 4.0;
    }
    let bw = (end - 50.0).max(14.0);
    ui.progress([ui.at(row, 50.0, bw), cy - crate::widgets::ls(2.0), bw, 4.0], (t.percent / 100.0) as f32, usage_color(t.percent, base));
}

/// A dashed line from `a` to `b`: `on` px dashes, `off` px gaps.
fn dashed(ui: &mut Ui, a: (f32, f32), b: (f32, f32), w: f32, on: f32, off: f32, color: Rgba) {
    let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
    let mut s = 0.0;
    while s < len {
        let e = (s + on).min(len);
        let at = |d: f32| (a.0 + (b.0 - a.0) * d / len, a.1 + (b.1 - a.1) * d / len);
        brand::stroke(ui, at(s), at(e), w, color);
        s += on + off;
    }
}

impl AiUsage {
    fn usage_accent(&self, cx: &Cx) -> Rgba {
        if self.id == "chatgpt" { cx.theme.accent } else { GREEN }
    }

    /// `BurnChart` in `[x, y, w, 104]`; returns its height with the caption.
    fn burn_chart(&self, ui: &mut Ui, x: f32, y: f32, w: f32, t: &Tier, now: i64) -> f32 {
        let cx = ui.cx;
        let accent = self.usage_accent(cx);
        let Some(p) = projection(t, now) else { return 0.0 };
        let h = 104.0;
        // Time runs left to right in every language.
        let px = |ms: i64| x + (ms - p.start) as f32 / (p.end - p.start) as f32 * w;
        let py = |pct: f64| y + h - (pct.clamp(0.0, 100.0) as f32 / 100.0) * (h - 8.0);
        let faint = cx.theme.faint;
        dashed(ui, (x, py(100.0)), (x + w, py(100.0)), 1.0, 2.0, 4.0, faint);
        ui.label_ltr("100%", 9.0, 400, x + w - 40.0, 40.0, py(100.0) - 7.0, Align::End, faint);
        let mut pts: Vec<(i64, f64)> = vec![(p.start, 0.0)];
        pts.extend(self.history.iter().copied().filter(|&(ts, _)| ts > p.start && ts < now));
        pts.push((now, t.percent));
        // Area under the line: one column per 2 px, fading down.
        let (x0, x1) = (px(p.start), px(now));
        let mut cxp = x0;
        let mut seg = 0;
        while cxp < x1 {
            let ms = p.start + ((cxp - x) / w * (p.end - p.start) as f32) as i64;
            while seg + 1 < pts.len() - 1 && pts[seg + 1].0 < ms {
                seg += 1;
            }
            let (a, b) = (pts[seg], pts[(seg + 1).min(pts.len() - 1)]);
            let f = if b.0 > a.0 { (ms - a.0) as f64 / (b.0 - a.0) as f64 } else { 1.0 };
            let top = py(a.1 + (b.1 - a.1) * f.clamp(0.0, 1.0));
            let cw = 2.0_f32.min(x1 - cxp);
            ui.quad(Quad::new(cxp, top, cw, y + h - top, with_alpha(accent, 0.32)).ramp(0.0, [0.0, 0.5, 1.0], [with_alpha(accent, 0.32), with_alpha(accent, 0.14), with_alpha(accent, 0.0)]));
            cxp += 2.0;
        }
        let line: Vec<(f32, f32)> = pts.iter().map(|&(ts, pct)| (px(ts), py(pct))).collect();
        brand::polyline(ui, &line, 2.2, accent);
        let end_pct = if p.out_at.is_some() { 100.0 } else { t.percent + p.pace * (p.end - now) as f64 };
        let end_x = px(p.out_at.unwrap_or(p.end));
        dashed(ui, (px(now), py(t.percent)), (end_x, py(end_pct)), 2.0, 4.0, 4.0, if p.out_at.is_some() { CORAL } else { cx.theme.muted });
        let (nx, ny) = (px(now), py(t.percent));
        ui.quad(Quad::new(nx - 8.0, ny - 8.0, 16.0, 16.0, with_alpha(accent, 0.22)).radius(8.0));
        ui.quad(Quad::new(nx - 3.6, ny - 3.6, 7.2, 7.2, accent).radius(3.6));
        let cy = y + h + 12.0;
        let start = when(cx, p.start);
        let sw = ui.measure(&start, 11.0, 400) + 4.0;
        let row = [x, y, w, h];
        ui.label_ltr(&start, 11.0, 400, ui.at(row, 0.0, sw), sw, cy, Align::Start, faint);
        let summary = match p.out_at {
            Some(o) => cx.tf("ai.outByPace", &[("when", &when(cx, o))]),
            None => cx.tf("ai.safePace", &[("when", &when(cx, p.end))]),
        };
        let c = if p.out_at.is_some() { CORAL } else { cx.theme.muted };
        ui.label(&summary, 11.0, 400, ui.at(row, sw + 8.0, w - sw - 8.0), w - sw - 8.0, cy, Align::End, c);
        h + 20.0
    }
}

/// Small uppercase section heading.
fn heading(ui: &mut Ui, r: [f32; 4], y: f32, label: &str) {
    let faint = ui.cx.theme.faint;
    let up = label.to_uppercase();
    ui.label(&up, 10.5, 600, r[0], r[2], y + 6.0, Align::Start, faint);
}

/// Route by widget ID even during loading. A stale account snapshot must never replace the local view.
fn local_source(id: &str) -> Option<&'static str> {
    match id {
        "chatgpt" => Some("Codex"),
        "claude" => Some("Claude Code"),
        _ => None,
    }
}

fn last_log(d: &Value) -> Option<DateTime<Local>> {
    if d["local"] != true {
        return None;
    }
    Local.timestamp_millis_opt(d["lastAt"].as_i64()?).single()
}

fn compact_tokens(lang: Lang, count: u64) -> String {
    if count < 1_000 {
        return count.to_string();
    }
    let mut n = count as f64;
    for suffix in ["K", "M", "B", "T", "P", "E"] {
        n /= 1_000.0;
        if n < 999.5 {
            let digits = usize::from(n < 10.0);
            return format!("{}{suffix}", format::max_decimal(lang, n, digits));
        }
    }
    count.to_string()
}

fn local_tile(ui: &mut Ui, r: [f32; 4], span: Span, source: &str, id: &str, d: &Value, busy: bool) {
    if ui.card(r, true) {
        ui.toggle_flyout = true;
    }
    let cx = ui.cx;
    let one = span == Span::One;
    let x = provider::mark(ui, r, id, if one { 18.0 } else { 22.0 });
    let w = r[2] - x - 6.0;
    let cy = r[1] + r[3] * 0.5;
    let dy = crate::widgets::ls(7.0);
    let partial = d["partial"] == true;
    let muted = if partial { AMBER } else { cx.theme.muted };
    if last_log(d).is_none() {
        let status = if busy { "Reading" } else if partial { "Partial" } else if one { "No logs" } else { "No local usage found" };
        let name = if one { "Local" } else { source };
        ui.label(name, cx.size.small, 600, ui.at(r, x, w), w, cy - dy, Align::Start, cx.theme.text);
        ui.label(status, cx.size.small, 400, ui.at(r, x, w), w, cy + dy, Align::Start, muted);
        return;
    }
    let col = if one { w } else { (w - 6.0) * 0.5 };
    for (i, (key, label)) in [("today", "Today"), ("week", "7 days")].into_iter().enumerate() {
        if one && i > 0 {
            break;
        }
        let offset = ui.at(r, x + i as f32 * (col + 6.0), col);
        let value = d[key]["total"].as_u64().map_or_else(|| "–".into(), |n| compact_tokens(cx.lang, n));
        let size = cx.size.font + 2.0;
        let measured = ui.measure(&value, size, 700).max(1.0);
        let size = size * (col / measured).clamp(0.7, 1.0);
        let align = if cx.rtl { Align::End } else { Align::Start };
        ui.label_ltr(&value, size, 700, offset, col, cy - dy, align, cx.theme.text);
        let caption = if !one && i == 0 && ui.measure("Today · local", cx.size.small, 400) < col { "Today · local" } else { label };
        ui.label(caption, cx.size.small, 400, offset, col, cy + dy, Align::Start, muted);
    }
}

/// Grouped counts normally fit. Very large values use the same suffixes as the dock.
fn local_table(ui: &mut Ui, r: [f32; 4], y: f32, d: &Value) -> f32 {
    let cx = ui.cx;
    let name_w = 83.0;
    let col = (r[2] - name_w - 24.0) * 0.5;
    let x = ui.at(r, 8.0, name_w);
    let rows = [("Input", "input"), ("Output", "output"), ("Cache read", "cacheRead"), ("Cache write", "cacheWrite"), ("Total", "total")];
    let height = 26.0 * (rows.len() + 1) as f32;
    ui.panel([r[0], y, r[2], height]);
    ui.label("Tokens", 11.0, 600, x, name_w, y + 13.0, Align::Start, cx.theme.muted);
    for (i, (name, key)) in rows.into_iter().enumerate() {
        let total = key == "total";
        let cy = y + 39.0 + i as f32 * 26.0;
        let weight = if total { 700 } else { 400 };
        if total {
            ui.quad(Quad::new(r[0] + 8.0, cy - 13.0, r[2] - 16.0, 1.0, cx.theme.track));
        }
        ui.label(name, 12.0, weight, x, name_w, cy, Align::Start, cx.theme.text);
        for (j, (period, caption)) in [("today", "Today"), ("week", "Last 7 days")].into_iter().enumerate() {
            let offset = ui.at(r, name_w + 8.0 + j as f32 * (col + 8.0), col);
            if i == 0 {
                ui.label(caption, 11.0, 600, offset, col, y + 13.0, Align::End, cx.theme.muted);
            }
            let value = d[period][key].as_u64().map_or_else(|| "–".into(), |n| {
                let grouped = format::int(cx.lang, n as f64);
                if ui.measure(&grouped, 12.0, weight) > col { compact_tokens(cx.lang, n) } else { grouped }
            });
            let align = if cx.rtl { Align::Start } else { Align::End };
            ui.label_ltr(&value, 12.0, weight, offset, col, cy, align, cx.theme.text);
        }
    }
    height
}

struct LoggedLimit {
    name: &'static str,
    percent: f64,
    as_of: i64,
    reset: i64,
}

fn logged_limit(d: &Value, now: i64) -> Option<LoggedLimit> {
    if d["local"] != true || d["source"] != "Codex" {
        return None;
    }
    let q = &d["quota"];
    let name = match q["minutes"].as_u64()? {
        300 => "5-hour limit",
        10_080 => "Weekly limit",
        _ => return None,
    };
    let percent = q["percent"].as_f64()?;
    let as_of = q["asOf"].as_i64()?;
    let reset = q["resetAt"].as_i64()?;
    if !(0.0..=100.0).contains(&percent) || as_of <= 0 || as_of > now || reset <= now || Local.timestamp_millis_opt(reset).single().is_none() {
        return None;
    }
    Some(LoggedLimit { name, percent, as_of, reset })
}

impl AiUsage {
    /// Shared button. Return the space remaining for the caption beside it.
    fn refresh_button(&self, ui: &mut Ui, r: [f32; 4], y: f32, busy: bool) -> f32 {
        let cx = ui.cx;
        let text_c = cx.theme.text;
        let label = cx.t(if busy { "common.loading" } else { "ai.refresh" });
        let bw = ui.measure(label, 12.0, 600) + 12.0 + 22.0;
        let br = [ui.at(r, r[2] - bw, bw), y + 8.0, bw, 28.0];
        let fill = if ui.hovered(br) { cx.theme.track } else { cx.theme.card_hover };
        ui.quad(Quad::new(br[0], br[1], bw, 28.0, fill).radius(14.0));
        ui.glyph(glyph::REFRESH, 11.0, ui.at(br, 11.0, 12.0) + 6.0, br[1] + 14.0, text_c);
        ui.label(label, 12.0, 600, ui.at(br, 28.0, bw - 34.0), bw - 34.0, br[1] + 14.0, Align::Start, text_c);
        if !busy && ui.clicked(br) {
            ui.act(Act::Refresh(self.id.to_string()));
        }
        r[2] - bw - 10.0
    }

    fn local_flyout(&self, ui: &mut Ui, r: [f32; 4], mut y: f32, d: &Value, busy: bool) -> f32 {
        let cx = ui.cx;
        let (text_c, muted) = (cx.theme.text, cx.theme.muted);
        let last = last_log(d);
        if last.is_some() {
            y += local_table(ui, r, y, d) + 8.0;
        } else {
            let empty = if busy { "Reading local logs…" } else { "No local token records in the last 7 days" };
            ui.panel([r[0], y, r[2], 46.0]);
            ui.label(empty, 12.0, 600, r[0], r[2], y + 23.0, Align::Center, text_c);
            y += 54.0;
        }
        if d["partial"] == true {
            ui.label("Partial results · Some logs could not be read", 11.0, 500, r[0], r[2], y + 8.0, Align::Start, AMBER);
            y += 22.0;
        }
        if self.id == "chatgpt" && let Some(q) = logged_limit(d, cx.now.timestamp_millis()) {
            let caption = format!("{} · {} used", q.name, format::percent(cx.lang, q.percent));
            ui.label(&caption, 12.0, 600, r[0], r[2], y + 10.0, Align::Start, text_c);
            ui.progress([r[0], y + 23.0, r[2], 5.0], (q.percent / 100.0) as f32, usage_color(q.percent, cx.theme.accent));
            let times = format!("Logged {} · Resets {}", when(cx, q.as_of), when(cx, q.reset));
            ui.label(&times, 11.0, 400, r[0], r[2], y + 41.0, Align::Start, muted);
            y += 52.0;
        }
        let lw = self.refresh_button(ui, r, y, busy);
        ui.label("Local logs on this PC", 12.0, 600, ui.at(r, 0.0, lw), lw, y + 14.0, Align::Start, text_c);
        let line = last.map_or_else(|| "Refresh checks local files".to_string(), |dt| {
            format!("Last log {} · {}", format::month_day(cx.lang, dt.date_naive()), format::time(cx.lang, &cx.settings.time_format, &dt))
        });
        ui.label(&line, 11.0, 400, ui.at(r, 0.0, lw), lw, y + 31.0, Align::Start, muted);
        y + 44.0 - r[1]
    }
}

impl DockWidget for AiUsage {
    fn tile(&mut self, ui: &mut Ui, r: [f32; 4], span: Span) {
        let cx = ui.cx;
        let v = provider::view(cx, self.id);
        if let Some(source) = local_source(self.id) {
            if !cx.settings.providers.read_local_usage {
                if ui.card(r, true) {
                    ui.act(Act::Setup(self.id.to_string()));
                }
                let x = provider::mark(ui, r, self.id, 18.0);
                let w = r[2] - x - 6.0;
                let cy = r[1] + r[3] * 0.5;
                if span == Span::One {
                    ui.label("Off", cx.size.small, 600, ui.at(r, x, w), w, cy, Align::Start, cx.theme.muted);
                } else {
                    ui.label(source, cx.size.font, 600, ui.at(r, x, w), w, cy - crate::widgets::ls(7.0), Align::Start, cx.theme.text);
                    ui.label("Enable local usage", cx.size.small, 400, ui.at(r, x, w), w, cy + crate::widgets::ls(7.0), Align::Start, cx.theme.muted);
                }
                return;
            }
            local_tile(ui, r, span, source, self.id, v.data.unwrap_or(&Value::Null), matches!(v.status, "loading" | "refreshing"));
            return;
        }
        let Some(d) = v.data else {
            provider::state_tile(ui, r, span, self.id, Mark::Brand(self.id), self.name, &v);
            return;
        };
        let now = cx.now.timestamp_millis();
        let all = tiers(d);
        // Not while a read runs, nor after one that failed: the figures shown then are the previous ones.
        if v.status == "ok" {
            if let Some(t) = chart_tier(&all) {
                self.record(t, now);
            }
        }
        if ui.card(r, true) {
            ui.toggle_flyout = true;
        }
        // No alert ring round the tile (removed on request: a red / amber outline clashed with the bar); the quota
        // toasts still warn at the thresholds.
        let one = span == Span::One;
        let s = if one { 26.0 } else { 24.0 };
        let x = provider::mark(ui, r, self.id, s);
        let cy = r[1] + r[3] / 2.0;
        let w = r[2] - x - 10.0;
        let (text_c, muted, small) = (cx.theme.text, cx.theme.muted, cx.size.small);
        if one {
            let top = all.iter().filter(|t| !t.missing).max_by(|a, b| a.percent.total_cmp(&b.percent));
            let big = top.map_or_else(|| "–".to_string(), |t| format::percent(cx.lang, t.percent));
            let healthy = if self.id == "chatgpt" { cx.theme.accent } else { text_c };
            let c = top.map_or(text_c, |t| usage_color(t.percent, healthy));
            ui.label_ltr(&big, cx.size.font + 5.0, 700, ui.at(r, x, w), w, cy - crate::widgets::ls(6.0), if cx.rtl { Align::End } else { Align::Start }, c);
            let sub = top.map_or(self.name, |t| tier_label(cx, t));
            ui.label(sub, small, 400, ui.at(r, x, w), w, cy + crate::widgets::ls(9.0), Align::Start, muted);
            return;
        }
        let long = span == Span::Three;
        let shown = &all[..all.len().min(if long { 3 } else { 2 })];
        let cur = d.get("currency").and_then(Value::as_str).unwrap_or("USD");
        let balance = match (num(d, "balance"), num(d, "budget")) {
            (Some(b), Some(_)) => {
                let m = format::money(cx.lang, b, cur, false);
                // The word only fits on the wide card; the amount alone is clear next to the bar.
                Some(if long { cx.tf("ai.left", &[("amount", &m)]) } else { m })
            }
            _ => None,
        };
        let mut rows = shown.len() as f32;
        if shown.len() < 2 {
            rows += 1.0;
        }
        let pitch = small + 4.0;
        let mut ry = cy - (rows - 1.0) * pitch / 2.0;
        if shown.len() < 2 {
            let plan = text(d, "plan");
            parts(ui, r, x, w, ry, small, 600, &[(self.name, text_c), (plan, cx.theme.faint)]);
            ry += pitch;
        }
        for t in shown {
            let b = (t.key == "credits").then_some(balance.as_deref()).flatten();
            tier_row(ui, r, x, w, ry, t, now, long, b, self.usage_accent(cx));
            ry += pitch;
        }
    }

    fn tick(&self, cx: &Cx, _open: bool) -> Option<f32> {
        // Reset countdowns and the burn chart move by the minute.
        Some(super::clock::to_next_minute(cx))
    }

    fn needs(&self, _open: bool) -> Vec<Need> {
        vec![Need::Providers]
    }

    fn flyout_width(&self, cx: &Cx) -> Option<f32> {
        if local_source(self.id).is_some() { return cx.settings.providers.read_local_usage.then_some(340.0); }
        provider::view(cx, self.id).data.map(|_| 340.0)
    }

    fn flyout(&mut self, ui: &mut Ui, r: [f32; 4]) -> f32 {
        let cx = ui.cx;
        let v = provider::view(cx, self.id);
        let source = local_source(self.id);
        if source.is_some() && !cx.settings.providers.read_local_usage { return 0.0; }
        let d = match v.data {
            Some(data) => data,
            None if source.is_some() => &Value::Null,
            None => return 0.0,
        };
        let (text_c, muted, faint) = (cx.theme.text, cx.theme.muted, cx.theme.faint);
        let mut y = r[1];
        // Header: brand, name, plan, close.
        let hcy = y + 14.0;
        brand::brand(ui, self.id, ui.at(r, 0.0, 26.0), y + 1.0, 26.0);
        let nw = ui.measure(self.name, 14.0, 700) + 2.0;
        ui.label(self.name, 14.0, 700, ui.at(r, 34.0, nw), nw, hcy, Align::Start, text_c);
        let plan = match source {
            Some(name) => name,
            None => text(d, "plan"),
        };
        if !plan.is_empty() {
            let pw = (ui.measure(plan, 11.0, 600) + 16.0).min(r[2] - 34.0 - nw - 8.0 - 36.0);
            let pr = [ui.at(r, 34.0 + nw + 8.0, pw), hcy - 10.0, pw, 20.0];
            ui.quad(Quad::new(pr[0], pr[1], pw, 20.0, cx.theme.card_hover).radius(10.0));
            ui.label(plan, 11.0, 600, pr[0], pw, hcy, Align::Center, text_c);
        }
        if ui.icon_button([ui.at(r, r[2] - 28.0, 28.0), y, 28.0, 28.0], glyph::CLOSE, 13.0, text_c, None) {
            ui.close_flyout = true;
        }
        y += 28.0 + 12.0;

        if source.is_some() {
            return self.local_flyout(ui, r, y, d, matches!(v.status, "loading" | "refreshing"));
        }
        let now = cx.now.timestamp_millis();
        let all = tiers(d);
        heading(ui, r, y, cx.t("ai.section.usage"));
        y += 12.0 + 8.0;
        let cur = d.get("currency").and_then(Value::as_str).unwrap_or("USD");
        for t in &all {
            let p = projection(t, now);
            let note = if let (true, Some(b)) = (t.key == "credits", num(d, "balance")) {
                cx.tf("ai.left", &[("amount", &format::money(cx.lang, b, cur, false))])
            } else if let Some(o) = p.as_ref().and_then(|p| p.out_at) {
                cx.tf("ai.outBy", &[("when", &when(cx, o))])
            } else if t.resets.is_some() {
                cx.tf("ai.resets", &[("when", &reset_label(cx, t, now, true))])
            } else {
                String::new()
            };
            let rcy = y + 8.0;
            let label = tier_label(cx, t);
            let lw = ui.measure(label, 12.5, 600) + 2.0;
            ui.label(label, 12.5, 600, ui.at(r, 0.0, lw), lw, rcy, Align::Start, text_c);
            let pct = percentage(cx, t);
            ui.label_ltr(&pct, 12.5, 700, ui.at(r, r[2] - 38.0, 38.0), 38.0, rcy, if cx.rtl { Align::Start } else { Align::End }, text_c);
            let room = r[2] - lw - 38.0 - 16.0;
            let c = if p.as_ref().is_some_and(|p| p.out_at.is_some()) { AMBER } else { muted };
            ui.label(&note, 11.5, 400, ui.at(r, lw + 8.0, room), room, rcy, Align::End, c);
            ui.progress([r[0], y + 18.0, r[2], 6.0], (t.percent / 100.0) as f32, usage_color(t.percent, self.usage_accent(cx)));
            y += 18.0 + 6.0 + 10.0;
        }
        y += 2.0;

        if let Some(t) = chart_tier(&all) {
            if projection(t, now).is_some() {
                let panel_y = y;
                let week = t.window_secs.unwrap_or(0.0) >= 6.0 * 86_400.0;
                let inner = [r[0] + 10.0, y + 10.0, r[2] - 20.0, 0.0];
                // The panel goes under what follows: draw it first at its known height.
                ui.panel([r[0], panel_y, r[2], 10.0 + 12.0 + 8.0 + 104.0 + 20.0 + 10.0]);
                heading(ui, inner, inner[1], cx.t(if week { "ai.section.week" } else { "ai.section.window" }));
                let h = self.burn_chart(ui, inner[0], inner[1] + 20.0, inner[2], t, now);
                y = panel_y + 10.0 + 20.0 + h + 10.0 + 12.0;
            }
        }

        heading(ui, r, y, cx.t("ai.section.subscription"));
        let lw = self.refresh_button(ui, r, y, v.status == "refreshing");
        let plan = if plan.is_empty() { cx.t("ai.planUnknown").to_string() } else { plan.to_string() };
        ui.label(&plan, 12.5, 600, ui.at(r, 0.0, lw), lw, y + 22.0, Align::Start, text_c);
        ui.label(&cx.tf("ai.sourceCaption", &[("name", self.name)]), 11.0, 400, ui.at(r, 0.0, lw), lw, y + 37.0, Align::Start, faint);
        y + 46.0 - r[1]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const H: i64 = 3_600_000;

    #[test]
    fn local_sources_do_not_fall_back_to_account_usage() {
        assert_eq!(local_source("chatgpt"), Some("Codex"));
        assert_eq!(local_source("claude"), Some("Claude Code"));
        assert_eq!(local_source("gemini"), None);
        assert!(last_log(&Value::Null).is_none());
        assert!(last_log(&serde_json::json!({"lastAt": H, "tiers": []})).is_none());
        assert!(last_log(&serde_json::json!({"local": true, "lastAt": null})).is_none());
        assert_eq!(last_log(&serde_json::json!({"local": true, "lastAt": H})).unwrap().timestamp_millis(), H);
    }

    #[test]
    fn token_counts_fit_compact_tiles() {
        assert_eq!(compact_tokens(Lang::En, 0), "0");
        assert_eq!(compact_tokens(Lang::En, 999), "999");
        assert_eq!(compact_tokens(Lang::En, 1_200), "1.2K");
        assert_eq!(compact_tokens(Lang::En, 999_500), "1M");
        assert_eq!(compact_tokens(Lang::En, 2_100_000_000), "2.1B");
    }

    #[test]
    fn logged_limit_hides_stale_and_invalid_snapshots() {
        let mut d = serde_json::json!({
            "local": true, "source": "Codex",
            "quota": {"minutes": 10080, "percent": 23.0, "asOf": H, "resetAt": 3*H}
        });
        let q = logged_limit(&d, 2 * H).unwrap();
        assert_eq!((q.name, q.percent), ("Weekly limit", 23.0));
        assert!(logged_limit(&d, 3 * H).is_none());
        assert!(logged_limit(&d, H - 1).is_none());
        d["quota"]["minutes"] = 300.into();
        assert_eq!(logged_limit(&d, 2 * H).unwrap().name, "5-hour limit");
        d["quota"]["percent"] = 110.into();
        assert!(logged_limit(&d, 2 * H).is_none());
        d["quota"] = Value::Null;
        assert!(logged_limit(&d, 2 * H).is_none());
    }

    fn tier(percent: f64, resets: i64, window_h: f64) -> Tier<'static> {
        Tier { key: "five_hour", label: "Session", percent, missing: false, resets: Some(resets), window_secs: Some(window_h * 3600.0) }
    }

    #[test]
    fn pace_and_projection_follow_the_webview() {
        // 5 h window, 1 h in (20 % elapsed): 50 % used is 30 points ahead.
        let now = 10 * H;
        let t = tier(50.0, now + 4 * H, 5.0);
        assert!(ahead_of_pace(&t, now));
        assert!(!ahead_of_pace(&tier(30.0, now + 4 * H, 5.0), now), "under 40 % never warns");
        let p = projection(&t, now).unwrap();
        assert_eq!((p.start, p.end), (9 * H, 14 * H));
        // 50 % in 1 h: the other 50 % lasts another hour, before the reset.
        assert_eq!(p.out_at, Some(11 * H));
        // 10 % in 1 h lasts 9 more hours: past the reset, no out time.
        assert_eq!(projection(&tier(10.0, now + 4 * H, 5.0), now).unwrap().out_at, None);
        // Outside the window: nothing to project.
        assert_eq!(projection(&t, 15 * H), None);
    }

    #[test]
    fn a_tier_without_a_figure_is_not_zero() {
        let v = serde_json::json!({"tiers":[{"key":"x","percent":0,"usageMissing":true},{"key":"y"},{"key":"z","percent":0}]});
        assert_eq!(tiers(&v).iter().map(|t| t.missing).collect::<Vec<_>>(), [true, true, false]);
    }

    #[test]
    fn the_chart_follows_the_longest_window() {
        let ts = [tier(10.0, 5 * H, 5.0), tier(20.0, 100 * H, 168.0), Tier { key: "credits", label: "Credits", percent: 5.0, missing: false, resets: None, window_secs: None }];
        assert_eq!(chart_tier(&ts).map(|t| t.percent), Some(20.0));
        let weekly_then_opus = [tier(10.0, 5 * H, 5.0), tier(86.0, 100 * H, 168.0), tier(35.0, 90 * H, 168.0)];
        assert_eq!(chart_tier(&weekly_then_opus).map(|t| t.percent), Some(86.0), "equal windows keep the first");
        assert_eq!(usage_color(95.0, GREEN), RED);
        assert_eq!(usage_color(75.0, GREEN), AMBER);
        assert_eq!(usage_color(10.0, GREEN), GREEN);
    }
}
