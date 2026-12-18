//! Explicit launches use a small set of game client commands. Never let the
//! Windows Internet shortcut handler interpret user-supplied URL files or icons.

use std::io::Read;
use std::path::Path;

use super::app_search::{clean_app_path, local_disk_path};

pub(super) struct GameShortcut {
    pub uri: String,
    pub icon: Option<String>,
    pub icon_index: i32,
}

pub(super) fn game_uri(uri: &str) -> bool {
    if uri.len() > 512 || !uri.is_ascii() {
        return false;
    }
    let lower = uri.to_ascii_lowercase();
    for prefix in ["steam://rungameid/", "steam://run/"] {
        if let Some(id) = lower.strip_prefix(prefix) {
            let id = id.strip_suffix('/').unwrap_or(id);
            return id.len() <= 20 && id.bytes().all(|b| b.is_ascii_digit()) && id.parse::<u64>().is_ok_and(|n| n > 0);
        }
    }
    if matches!(
        lower.as_str(),
        "steam://open/main" | "steam://open/games" | "steam://open/library"
    ) {
        return true;
    }
    let Some(epic) = lower.strip_prefix("com.epicgames.launcher://apps/") else {
        return false;
    };
    let Some((app, query)) = epic.split_once('?') else {
        return false;
    };
    let valid = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b));
    matches!(query, "action=launch" | "action=launch&silent=true")
        && matches!(app.split("%3a").count(), 1 | 3)
        && app.split("%3a").all(valid)
}

pub(super) fn is_url(path: &str) -> bool {
    Path::new(path)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("url"))
}

/// Only local metadata is read here. A network IconFile is ignored. The shell
/// receives the validated game command alone, never the original shortcut.
pub(super) fn read(path: &str) -> Option<GameShortcut> {
    const MAX_SIZE: u64 = 65536;
    if !is_url(path) || !local_disk_path(path) {
        return None;
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(MAX_SIZE + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_SIZE {
        return None;
    }
    let mut game = parse(&bytes)?;
    game.icon = game.icon.filter(|file| {
        Path::new(file)
            .extension()
            .is_some_and(|ext| ["ico", "exe", "dll"].iter().any(|s| ext.eq_ignore_ascii_case(s)))
            && local_disk_path(file)
    });
    Some(game)
}

fn parse(bytes: &[u8]) -> Option<GameShortcut> {
    let text = if let Some(raw) = bytes.strip_prefix(&[0xff, 0xfe]) {
        if raw.len() % 2 != 0 {
            return None;
        }
        String::from_utf16(
            &raw.chunks_exact(2)
                .map(|b| u16::from_le_bytes([b[0], b[1]]))
                .collect::<Vec<_>>(),
        )
        .ok()?
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    };
    if text.contains('\0') {
        return None;
    }
    let (mut active, mut uri, mut icon, mut icon_index) = (false, None, None, 0);
    for line in text.trim_start_matches('\u{feff}').lines().map(str::trim) {
        if line.starts_with('[') {
            active = line.eq_ignore_ascii_case("[InternetShortcut]");
        } else if active {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            if key.trim().eq_ignore_ascii_case("URL") {
                if uri.is_some() || !game_uri(value.trim()) {
                    return None;
                }
                uri = Some(value.trim().to_string());
            } else if key.trim().eq_ignore_ascii_case("IconFile") {
                icon = Some(clean_app_path(value));
            } else if key.trim().eq_ignore_ascii_case("IconIndex") {
                icon_index = value.trim().parse().unwrap_or(0);
            }
        }
    }
    Some(GameShortcut { uri: uri?, icon, icon_index })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_explicit_game_launches() {
        for good in [
            "steam://rungameid/730",
            "STEAM://Run/123/",
            "steam://rungameid/18446744073709551615",
            "com.epicgames.launcher://apps/Fortnite?action=launch&silent=true",
            "com.epicgames.launcher://apps/ns%3Aitem%3AAPP_2?action=launch&silent=true",
        ] {
            assert!(game_uri(good), "{good}");
        }
        for bad in [
            "https://example.com",
            "steam://run/",
            "steam://run/0",
            "steam://run/42?foo",
            "steam://rungameid/123/args",
            "steam://run/12 -arg",
            "steam://run/123\n",
            "steam://run/18446744073709551616",
            "steam://openurl/https://example.com",
            "steam://install/123",
            "steam://run/1%20--help",
            "com.epicgames.launcher://apps/a?other=1",
            "com.epicgames.launcher://apps/a%2fb?action=launch&silent=true",
        ] {
            assert!(!game_uri(bad), "{bad}");
        }
    }

    #[test]
    fn url_file_uses_only_the_game_command() {
        let indexed = parse(b"[InternetShortcut]\nURL=steam://run/730\nIconIndex=-123\nIconFile=C:\\Games\\icons.dll").unwrap();
        assert_eq!(indexed.icon_index, -123);
        let sample = "[InternetShortcut]\r\nIconFile=\\\\host\\icon.ico\r\nURL=steam://rungameid/730\r\n";
        assert_eq!(parse(sample.as_bytes()).unwrap().uri, "steam://rungameid/730");
        let utf16: Vec<u8> = format!("\u{feff}{sample}")
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert_eq!(parse(&utf16).unwrap().uri, "steam://rungameid/730");
        for bad in [
            "URL=steam://run/730",
            "[InternetShortcut]\nURL=javascript:alert()",
            "[InternetShortcut]\nURL=steam://run/42\nURL=steam://run/48",
            "[InternetShortcut]\nURL=https://example.com",
            "[InternetShortcut]\nURL=file://host/share",
        ] {
            assert!(parse(bad.as_bytes()).is_none());
        }
    }
}
