//! Gmail unread + today's delta; X, YouTube, Instagram and TikTok follower / subscriber counters
//! Compatibility views for existing layouts. No web links.

use super::data::{num, text};
use super::provider::{self, Mark, parts};
use super::ui::{GREEN, RED, Ui};
use super::{Act, DockWidget, Need, Span, format};
use crate::ui::paint::Align;

pub fn make(id: &str) -> Option<Box<dyn DockWidget>> {
    Some(match id {
        "gmail" => Box::new(Gmail),
        "x" => Box::new(Social { id: "x", name: "X" }),
        "youtube" => Box::new(Social { id: "youtube", name: "YouTube" }),
        "instagram" => Box::new(Social { id: "instagram", name: "Instagram" }),
        "tiktok" => Box::new(Social { id: "tiktok", name: "TikTok" }),
        "links" => Box::new(Links),
        _ => return None,
    })
}

/// The big count of a 1x1 tile: a Small dock's tile is narrower than « 3,857 » at that size, so the count
/// shrinks to fit (down to the small text size) instead of being truncated to « 3,… ».
fn count_size(ui: &mut Ui, text: &str, w: f32) -> f32 {
    let (big, small) = (ui.cx.size.font + 5.0, ui.cx.size.small);
    let tw = ui.measure(text, big, 600);
    if tw > w && tw > 0.0 { (big * w / tw).max(small) } else { big }
}

struct Gmail;

impl DockWidget for Gmail {
    fn tile(&mut self, ui: &mut Ui, r: [f32; 4], span: Span) {
        let cx = ui.cx;
        let v = provider::view(cx, "gmail");
        let Some(d) = v.data else {
            provider::state_tile(ui, r, span, "gmail", Mark::Brand("gmail"), "Gmail", &v);
            return;
        };
        ui.card(r, false);
        let unread = num(d, "unread").unwrap_or(0.0);
        let x = provider::mark(ui, r, "gmail", 22.0);
        let cy = r[1] + r[3] / 2.0;
        let w = r[2] - x - 10.0;
        let (text_c, muted) = (cx.theme.text, cx.theme.muted);
        let count = format::count(cx.lang, unread);
        if span == Span::One {
            if unread > 0.0 {
                let label = if unread > 99.0 { "99+".to_string() } else { (unread as i64).to_string() };
                provider::badge(ui, r, 22.0, &label, RED);
            }
            let fs = count_size(ui, &count, w);
            ui.label_ltr(&count, fs, 600, ui.at(r, x, w), w, cy, if cx.rtl { Align::End } else { Align::Start }, text_c);
            return;
        }
        parts(ui, r, x, w, cy - crate::widgets::ls(7.0), cx.size.font, 600, &[(&count, text_c), (cx.t("gmail.unread"), text_c)]);
        let today = cx.tf("social.today", &[("delta", &format::signed(cx.lang, num(d, "today").unwrap_or(0.0)))]);
        ui.label(&today, cx.size.small, 400, ui.at(r, x, w), w, cy + crate::widgets::ls(8.0), Align::Start, muted);
    }

    fn needs(&self, _open: bool) -> Vec<Need> {
        vec![Need::Providers]
    }
}

struct Social {
    id: &'static str,
    name: &'static str,
}

impl DockWidget for Social {
    fn tile(&mut self, ui: &mut Ui, r: [f32; 4], span: Span) {
        let cx = ui.cx;
        let v = provider::view(cx, self.id);
        let Some(d) = v.data else {
            provider::state_tile(ui, r, span, self.id, Mark::Brand(self.id), self.name, &v);
            return;
        };
        ui.card(r, false);
        let x = provider::mark(ui, r, self.id, 22.0);
        let cy = r[1] + r[3] / 2.0;
        let w = r[2] - x - 10.0;
        let followers = format::count(cx.lang, num(d, "followers").unwrap_or(0.0));
        let fs = count_size(ui, &followers, w);
        ui.label_ltr(&followers, fs, 600, ui.at(r, x, w), w, cy - crate::widgets::ls(6.0), if cx.rtl { Align::End } else { Align::Start }, cx.theme.text);
        let delta = num(d, "deltaToday").unwrap_or(0.0);
        let c = if delta >= 0.0 { GREEN } else { RED };
        let signed = format::signed(cx.lang, delta);
        let small = cx.size.small;
        if span == Span::One {
            ui.label_ltr(&signed, small, 400, ui.at(r, x, w), w, cy + crate::widgets::ls(9.0), if cx.rtl { Align::End } else { Align::Start }, c);
            return;
        }
        let metric = if text(d, "metric") == "subscribers" { cx.t("social.subscribers") } else { cx.t("social.followers") };
        let today = cx.tf("social.today", &[("delta", &signed)]);
        parts(ui, r, x, w, cy + crate::widgets::ls(9.0), small, 400, &[(metric, cx.theme.muted), ("·", cx.theme.muted), (&today, c)]);
    }

    fn needs(&self, _open: bool) -> Vec<Need> {
        vec![Need::Providers]
    }
}

/// Old layouts used this ID for web links. It now opens only the local preferences.
struct Links;

impl DockWidget for Links {
    fn tile(&mut self, ui: &mut Ui, r: [f32; 4], span: Span) {
        let cx = ui.cx;
        if ui.card(r, true) {
            ui.act(Act::SableSettings);
        }
        let cy = r[1] + r[3] * 0.5;
        let x = if span == Span::One { r[0] + r[2] * 0.5 } else { ui.at(r, 10.0, 20.0) + 10.0 };
        ui.glyph(super::ui::glyph::SETTINGS, 18.0, x, cy, cx.theme.text);
        if span != Span::One {
            ui.label("Sable Dock settings", cx.size.font, 600, ui.at(r, 38.0, r[2] - 46.0), r[2] - 46.0, cy, Align::Start, cx.theme.text);
        }
    }
}
