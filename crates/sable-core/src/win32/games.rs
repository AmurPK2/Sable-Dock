//! « Gaming Hub »: the games installed on this PC, read from the launchers' own files (Steam app manifests, Epic
//! manifests, Riot metadata), then the Start menu shortcuts whose program lives in a game library (Battle.net, GOG, EA,
//! Ubisoft, Rockstar…) or is a known game (Roblox, Minecraft). Nothing is launched or written here.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde::Serialize;
use windows::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};

use super::app_search::{self, fold};
use crate::storage::db::Db;
use super::{apps_enum, dock::is_game_path, uninstall::reg_value};

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Game {
    pub name: String,
    /// `steam`, `epic`, `riot`, `other`, or `app` (added by the user).
    pub source: &'static str,
    /// What to open: a URI (`steam://rungameid/…`), a `.lnk` or an `.exe`.
    pub launch: String,
    /// Arguments for `launch` (Riot's client), empty otherwise.
    pub args: String,
    /// Icon: `file:<path>` for images, `index:<n>|<path>` for indexed resources, or a normal app icon key.
    pub icon: String,
}

/// Steam tools that are not games.
const STEAM_SKIP: &[&str] = &["228980", "431960", "250820", "1070560", "1391110", "1628350"];
const SKIP_WORDS: &[&str] = &["redistributable", "proton", "steam linux runtime", "steamvr", "uninstall", "launcher", "support", "readme", "manual", "website", "sdk", "settings", "server"];
/// Games whose program does not sit in a game library folder.
const KNOWN: &[&str] = &["roblox player", "minecraft", "lunar client", "osu!", "league of legends", "fortnite"];

static CACHE: Mutex<Option<(Instant, Vec<Game>)>> = Mutex::new(None);

/// Every installed game, A to Z (re-read at most once a minute).
pub fn list() -> Vec<Game> {
    if let Some((at, games)) = CACHE.lock().as_ref() {
        if at.elapsed() < Duration::from_secs(60) {
            return games.clone();
        }
    }
    let mut games = Vec::new();
    steam(&mut games);
    epic(&mut games);
    riot(&mut games);
    others(&mut games);
    games.sort_by_key(|g| fold(&g.name));
    *CACHE.lock() = Some((Instant::now(), games.clone()));
    games
}

const ADDED: &str = "launcher_apps";
const HIDDEN: &str = "launcher_hidden";

/// What tells two games apart: Riot's share one program, only the arguments differ.
fn key(launch: &str, args: &str) -> String {
    format!("{launch} {args}").trim_end().to_lowercase()
}

fn hidden(db: &Db) -> Vec<String> {
    db.kv_get(HIDDEN).and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default()
}

/// How many games found on this PC the user took out of the launcher.
pub fn hidden_count(db: &Db) -> usize {
    hidden(db).len()
}

/// Shows the games taken out again.
pub fn restore(db: &Db) -> Result<(), String> {
    db.kv_set(HIDDEN, "[]").map_err(|e| e.to_string())
}

/// The apps the user added to the launcher, as (name, target).
fn added(db: &Db) -> Vec<(String, String)> {
    db.kv_get(ADDED).and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default()
}

fn save(db: &Db, apps: &[(String, String)]) -> Result<(), String> {
    let json = serde_json::to_string(apps).map_err(|e| e.to_string())?;
    db.kv_set(ADDED, &json).map_err(|e| e.to_string())
}

/// The launcher: the games found, then what the user added, A to Z together.
pub fn launcher(db: &Db) -> Vec<Game> {
    let out = hidden(db);
    with_added(list().into_iter().filter(|g| !out.contains(&key(&g.launch, &g.args))).collect(), added(db))
}

fn with_added(mut games: Vec<Game>, added: Vec<(String, String)>) -> Vec<Game> {
    for (name, path) in added {
        if !games.iter().any(|g| g.launch.eq_ignore_ascii_case(&path)) {
            games.push(Game { name, source: "app", icon: path.clone(), launch: path, args: String::new() });
        }
    }
    games.sort_by_key(|g| fold(&g.name));
    games
}

/// A program or shortcut on this PC.
fn program(path: &str) -> bool {
    let p = Path::new(path);
    if super::game_shortcut::is_url(path) {
        return super::game_shortcut::read(path).is_some();
    }
    app_search::local_disk_path(path) && p.extension().is_some_and(|e| ["exe", "lnk"].iter().any(|x| e.eq_ignore_ascii_case(x))) && p.is_file()
}

/// Adds a program, a shortcut or an app of the index (Store apps). No name: the file's.
pub fn add(db: &Db, path: &str, name: Option<&str>) -> Result<(), String> {
    if !program(path) && !app_search::all().iter().any(|h| h.path.eq_ignore_ascii_case(path)) {
        return Err("only programs and shortcuts of this PC can be added".into());
    }
    let name = name.or_else(|| Path::new(path).file_stem()?.to_str()).unwrap_or(path).to_string();
    let mut apps = added(db);
    if !apps.iter().any(|(_, p)| p.eq_ignore_ascii_case(path)) {
        apps.push((name, path.to_string()));
    }
    save(db, &apps)
}

/// Takes a game or an added app out of the launcher; nothing is uninstalled. A game found again stays out.
pub fn remove(db: &Db, launch: &str, args: &str) -> Result<(), String> {
    let mut apps = added(db);
    let n = apps.len();
    apps.retain(|(_, p)| !p.eq_ignore_ascii_case(launch));
    if apps.len() < n {
        return save(db, &apps);
    }
    let (mut out, key) = (hidden(db), key(launch, args));
    if !out.contains(&key) {
        out.push(key);
    }
    let json = serde_json::to_string(&out).map_err(|e| e.to_string())?;
    db.kv_set(HIDDEN, &json).map_err(|e| e.to_string())
}

fn skipped(name: &str) -> bool {
    let n = name.to_lowercase();
    SKIP_WORDS.iter().any(|w| n.contains(w))
}

fn known(games: &[Game], name: &str) -> bool {
    let f = fold(name);
    games.iter().any(|g| fold(&g.name) == f)
}

/// `"key"  "value"` from a Valve KeyValues text (.acf / .vdf), the first one found. Pure.
pub fn vdf_value(text: &str, key: &str) -> Option<String> {
    let want = format!("\"{}\"", key.to_lowercase());
    text.lines().find_map(|l| {
        let l = l.trim();
        if !l.to_lowercase().starts_with(&want) {
            return None;
        }
        let rest = l[want.len()..].trim();
        let v = rest.strip_prefix('"')?.strip_suffix('"')?;
        Some(v.replace("\\\\", "\\"))
    })
}

/// Every `"path"` of a `libraryfolders.vdf`. Pure.
pub fn vdf_paths(text: &str) -> Vec<String> {
    text.lines().filter(|l| l.trim().to_lowercase().starts_with("\"path\"")).filter_map(|l| vdf_value(l, "path")).collect()
}

fn steam_root() -> Option<PathBuf> {
    reg_value(HKEY_CURRENT_USER, r"Software\Valve\Steam", "SteamPath").map(|p| PathBuf::from(p.replace('/', "\\")))
}

/// DisplayIcon can be quoted and may end in a signed resource index. Preserve commas in filenames.
fn display_icon(value: &str) -> (String, i32) {
    let value = value.trim().trim_matches('"');
    let (path, index) = value.rsplit_once(',').and_then(|(p, i)| Some((p, i.trim().parse::<i32>().ok()?))).unwrap_or((value, 0));
    (app_search::clean_app_path(path), index)
}

/// Only image files go to the image decoder. Read program icons as Windows resources.
fn steam_resource(path: &str, index: i32) -> Option<String> {
    let p = Path::new(path);
    if !app_search::local_disk_path(path) || !p.is_file() {
        return None;
    }
    match p.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "ico" | "png" | "jpg" | "jpeg" => {
            // Ignore empty downloads and stale cache entries without decoding a whole image here.
            let mut file = std::fs::File::open(p).ok()?;
            if !(16..=16 * 1024 * 1024).contains(&file.metadata().ok()?.len()) {
                return None;
            }
            let mut header = [0u8; 8];
            file.read_exact(&mut header).ok()?;
            let image = header == *b"\x89PNG\r\n\x1a\n" || header.starts_with(b"\xff\xd8\xff")
                || (header.starts_with(&[0, 0, 1, 0]) && header[4..6] != [0, 0]);
            image.then(|| format!("file:{path}"))
        }
        "exe" if p.file_name()?.eq_ignore_ascii_case("steam.exe") => None,
        "exe" if index == 0 => super::tray_icons::has_own_icon(path).then(|| path.to_owned()),
        "exe" | "dll" => Some(format!("index:{index}|{path}")),
        _ => None,
    }
}

fn registered_steam_icon(id: &str) -> Option<String> {
    const UNINSTALL: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";
    let keys: [(HKEY, &str); 3] = [
        (HKEY_LOCAL_MACHINE, UNINSTALL),
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall"),
        (HKEY_CURRENT_USER, UNINSTALL),
    ];
    keys.iter().find_map(|(hive, base)| {
        let value = reg_value(*hive, &format!(r"{base}\Steam App {id}"), "DisplayIcon")?;
        let (path, index) = display_icon(&value);
        steam_resource(&path, index)
    })
}

/// The one file of `dir` that `keep` accepts (a lower-case name); None when several fit.
fn only_file(dir: &Path, keep: impl Fn(&str) -> bool) -> Option<PathBuf> {
    if !app_search::local_disk_path(&dir.to_string_lossy()) {
        return None;
    }
    let mut found = std::fs::read_dir(dir).ok()?.flatten().filter(|e| keep(&e.file_name().to_string_lossy().to_lowercase())).map(|e| e.path());
    found.next().filter(|p| found.next().is_none() && app_search::local_disk_path(&p.to_string_lossy()))
}

/// A program at the top of a game's folder that can be the game itself.
fn game_exe(name: &str) -> bool {
    name.ends_with(".exe") && name != "steam.exe" && ![
        "crashhandler", "crashreport", "crashpad", "unins", "setup", "install", "redist", "helper", "anticheat", "anti-cheat",
        "battleye", "updater", "service", "server", "shadercompileworker", "webview", "steamweb", "launcher",
    ].iter().any(|w| name.contains(w))
}

/// Steam's small copy of a game's icon: `<40 hex digits>.jpg`.
fn steam_small_icon(name: &str) -> bool {
    name.strip_suffix(".jpg").is_some_and(|hash| hash.len() == 40 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Steam keeps the square icon beside rectangular cover art. Never pick an arbitrary image.
fn cached_steam_icon(root: &Path, id: &str) -> Option<String> {
    let cache = root.join(r"appcache\librarycache");
    let dir = cache.join(id);
    if let Some(icon) = only_file(&dir, steam_small_icon).and_then(|p| steam_resource(p.to_str()?, 0)) {
        return Some(icon);
    }
    for ext in ["png", "jpg", "ico"] {
        for path in [dir.join(format!("icon.{ext}")), cache.join(format!("{id}_icon.{ext}"))] {
            if let Some(icon) = path.to_str().and_then(|p| steam_resource(p, 0)) {
                return Some(icon);
            }
        }
    }
    None
}

/// A game client can list network libraries or online-only files. Avoid
/// triggering a remote read while populating the launcher in the background.
fn read_manifest(path: impl AsRef<Path>) -> std::io::Result<String> {
    let path = path.as_ref();
    if !app_search::local_disk_path(&path.to_string_lossy()) {
        return Err(std::io::ErrorKind::PermissionDenied.into());
    }
    std::fs::read_to_string(path)
}

struct SteamInstall {
    id: String,
    name: String,
    folder: Option<PathBuf>,
}

/// Share manifest discovery between the Gaming Hub and the icon worker. Do not
/// recursively call list() from an icon lookup: that also enumerates shell shortcuts.
static STEAM_INSTALLS: Mutex<Option<(Instant, PathBuf, Arc<Vec<SteamInstall>>)>> = Mutex::new(None);

fn steam_installs(root: &Path) -> Arc<Vec<SteamInstall>> {
    if let Some((at, cached_root, entries)) = STEAM_INSTALLS.lock().as_ref() {
        if root == cached_root && at.elapsed() < Duration::from_secs(60) {
            return Arc::clone(entries);
        }
    }
    let mut installed_games = Vec::new();
    let mut libraries = vec![root.to_owned()];
    if let Ok(text) = read_manifest(root.join(r"steamapps\libraryfolders.vdf")) {
        for p in vdf_paths(&text) {
            let p = PathBuf::from(p);
            if !libraries.iter().any(|l| l.to_string_lossy().eq_ignore_ascii_case(&p.to_string_lossy())) {
                libraries.push(p);
            }
        }
    }
    for lib in libraries {
        let dir = lib.join("steamapps");
        if !app_search::local_disk_path(&dir.to_string_lossy()) {
            continue;
        }
        let Ok(dir) = std::fs::read_dir(dir) else { continue };
        for entry in dir.flatten() {
            let file = entry.file_name().to_string_lossy().to_lowercase();
            if !(file.starts_with("appmanifest_") && file.ends_with(".acf")) {
                continue;
            }
            let Ok(text) = read_manifest(entry.path()) else { continue };
            let (Some(id), Some(name)) = (vdf_value(&text, "appid"), vdf_value(&text, "name")) else { continue };
            // StateFlags 4 = fully installed.
            let installed = vdf_value(&text, "StateFlags").and_then(|f| f.parse::<u32>().ok()).is_some_and(|f| f & 4 != 0);
            if !installed || !valid_steam_id(&id) || file != format!("appmanifest_{id}.acf") || STEAM_SKIP.contains(&id.as_str()) || skipped(&name) {
                continue;
            }
            let folder = vdf_value(&text, "installdir")
                .filter(|f| !f.is_empty() && !f.contains(['/', '\\', ':', '\0']) && !f.ends_with(['.', ' ']))
                .map(|f| lib.join(r"steamapps\common").join(f));
            installed_games.push(SteamInstall { id, name, folder });
        }
    }
    let entries = Arc::new(installed_games);
    *STEAM_INSTALLS.lock() = Some((Instant::now(), root.to_owned(), Arc::clone(&entries)));
    entries
}

fn valid_steam_id(id: &str) -> bool {
    id.len() <= 20 && id.bytes().all(|c| c.is_ascii_digit()) && id.parse::<u64>().is_ok_and(|n| n > 0)
}

fn steam_uri_id(uri: &str) -> Option<&str> {
    let (command, id) = uri.strip_suffix('/').unwrap_or(uri).rsplit_once('/')?;
    (valid_steam_id(id) && (command.eq_ignore_ascii_case("steam://run") || command.eq_ignore_ascii_case("steam://rungameid"))).then_some(id)
}

fn installed_exe_icon(install: &SteamInstall) -> Option<String> {
    let exe = only_file(install.folder.as_deref()?, game_exe)?;
    steam_resource(exe.to_str()?, 0)
}

/// A Steam shortcut can outlive its IconFile. Always look up its own numeric app ID.
pub(super) fn steam_icon_for_uri(uri: &str) -> Option<String> {
    let id = steam_uri_id(uri)?;
    registered_steam_icon(id).or_else(|| {
        let root = steam_root()?;
        cached_steam_icon(&root, id).or_else(|| {
            steam_installs(&root).iter().find(|entry| entry.id == id).and_then(installed_exe_icon)
        })
    })
}

fn steam_game_folder(exe: &str) -> Option<String> {
    let path = exe.replace('/', "\\").to_ascii_lowercase();
    let (lib, rest) = path.rsplit_once(r"\steamapps\common\")?;
    let (dir, relative) = rest.split_once('\\')?;
    if dir.is_empty() || !game_exe(relative.rsplit('\\').next()?) || relative.split('\\').any(|part| {
        matches!(part, "support" | "tools" | "thirdparty" | "redist" | "_commonredist" | "battleye" | "easyanticheat" | "crash" | "launcher")
    }) {
        return None;
    }
    Some(format!(r"{lib}\steamapps\common\{dir}"))
}

/// Icon worker only. Match the exact installed library and directory, including
/// nested binaries. Avoid returning the same executable to the icon resolver.
pub(super) fn steam_icon_for_exe(exe: &str) -> Option<String> {
    let folder = steam_game_folder(exe)?;
    if !app_search::local_disk_path(exe) {
        return None;
    }
    let root = steam_root()?;
    let entries = steam_installs(&root);
    let entry = entries.iter().find(|g| g.folder.as_ref().is_some_and(|p| p.to_string_lossy().replace('/', "\\").eq_ignore_ascii_case(&folder)))?;
    registered_steam_icon(&entry.id)
        .filter(|key| !key.replace('/', "\\").eq_ignore_ascii_case(&exe.replace('/', "\\")))
        .or_else(|| cached_steam_icon(&root, &entry.id))
}

fn steam(out: &mut Vec<Game>) {
    let Some(root) = steam_root() else { return };
    for install in steam_installs(&root).iter() {
        if known(out, &install.name) {
            continue;
        }
        let id = &install.id;
        let icon = registered_steam_icon(id)
            .or_else(|| cached_steam_icon(&root, id))
            .or_else(|| installed_exe_icon(install))
            .unwrap_or_default();
        out.push(Game { name: install.name.clone(), source: "steam", launch: format!("steam://rungameid/{id}"), args: String::new(), icon });
    }
}

fn epic(out: &mut Vec<Game>) {
    let dir = std::env::var("ProgramData").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from(r"C:\ProgramData")).join(r"Epic\EpicGamesLauncher\Data\Manifests");
    if !app_search::local_disk_path(&dir.to_string_lossy()) {
        return;
    }
    let Ok(dir) = std::fs::read_dir(dir) else { return };
    for entry in dir.flatten() {
        if !entry.file_name().to_string_lossy().to_lowercase().ends_with(".item") {
            continue;
        }
        let Some(m) = read_manifest(entry.path()).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()) else { continue };
        let s = |k: &str| m.get(k).and_then(serde_json::Value::as_str).unwrap_or_default().to_string();
        let games = m.get("AppCategories").and_then(serde_json::Value::as_array).is_none_or(|c| c.iter().any(|v| v.as_str() == Some("games")));
        let (name, app) = (s("DisplayName"), s("AppName"));
        if name.is_empty() || app.is_empty() || !games || m.get("bIsIncompleteInstall").and_then(serde_json::Value::as_bool) == Some(true) || known(out, &name) {
            continue;
        }
        let (ns, item) = (s("CatalogNamespace"), s("CatalogItemId"));
        let launch = if ns.is_empty() || item.is_empty() {
            format!("com.epicgames.launcher://apps/{app}?action=launch&silent=true")
        } else {
            format!("com.epicgames.launcher://apps/{ns}%3A{item}%3A{app}?action=launch&silent=true")
        };
        let exe = Path::new(&s("InstallLocation")).join(s("LaunchExecutable").replace('/', "\\"));
        // A generic bootstrapper can have no artwork. Look beside it for
        // the game's own, name-matched binary without changing what launches.
        let icon_name = format!("{}.exe", name.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>());
        let native = exe.with_file_name(icon_name);
        let icon = [native, exe].into_iter().find_map(|p| {
            let file = p.to_str()?;
            (app_search::local_disk_path(file) && p.is_file() && super::tray_icons::has_own_icon(file)).then(|| file.to_owned())
        }).unwrap_or_default();
        out.push(Game { name, source: "epic", launch, args: String::new(), icon });
    }
}

/// `product_install_full_path: "C:/Riot Games/VALORANT/live"` from a Riot product settings file. Pure.
pub fn yaml_value(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|l| {
        let (k, v) = l.trim().split_once(':')?;
        (k.trim() == key).then(|| v.trim().trim_matches('"').to_string()).filter(|v| !v.is_empty())
    })
}

fn riot(out: &mut Vec<Game>) {
    let data = std::env::var("ProgramData").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from(r"C:\ProgramData")).join("Riot Games");
    let client = read_manifest(data.join("RiotClientInstalls.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|j| j.get("rc_default").and_then(serde_json::Value::as_str).map(|p| p.replace('/', "\\")))
        .unwrap_or_else(|| r"C:\Riot Games\Riot Client\RiotClientServices.exe".into());
    if !app_search::local_disk_path(&client) || !Path::new(&client).is_file() {
        return;
    }
    let metadata = data.join("Metadata");
    if !app_search::local_disk_path(&metadata.to_string_lossy()) {
        return;
    }
    let Ok(dir) = std::fs::read_dir(metadata) else { return };
    for entry in dir.flatten() {
        let folder = entry.file_name().to_string_lossy().into_owned();
        let Some(product) = folder.strip_suffix(".live") else { continue };
        let settings = entry.path().join(format!("{folder}.product_settings.yaml"));
        let Some(path) = read_manifest(settings).ok().and_then(|t| yaml_value(&t, "product_install_full_path")) else { continue };
        if !app_search::local_disk_path(&path) || !Path::new(&path).is_dir() {
            continue;
        }
        let name = match product {
            "valorant" => "VALORANT",
            "league_of_legends" => "League of Legends",
            "teamfighttactics" => "Teamfight Tactics",
            "bacon" => "Legends of Runeterra",
            "lion" => "2XKO",
            other => other,
        }
        .to_string();
        if known(out, &name) {
            continue;
        }
        let ico = entry.path().join(format!("{folder}.ico"));
        let icon = if app_search::local_disk_path(&ico.to_string_lossy()) && ico.is_file() { format!("file:{}", ico.display()) } else { String::new() };
        out.push(Game { name, source: "riot", launch: client.clone(), args: format!("--launch-product={product} --launch-patchline=live"), icon });
    }
}

fn others(out: &mut Vec<Game>) {
    for hit in app_search::all() {
        if skipped(&hit.name) || known(out, &hit.name) {
            continue;
        }
        let lower = hit.name.to_lowercase();
        let is_known = KNOWN.iter().any(|k| lower.starts_with(k));
        let lnk = hit.path.to_lowercase().ends_with(".lnk");
        if !is_known && !lnk {
            continue;
        }
        if !is_known && !apps_enum::target_exe(&hit.path).is_some_and(|t| is_game_path(&t)) {
            continue;
        }
        // Desktop shortcuts named « Jouer à X » / « Play X ».
        let name = ["Jouer à ", "Jouer a ", "Play "].iter().find_map(|p| hit.name.strip_prefix(p)).unwrap_or(&hit.name).to_string();
        if known(out, &name) {
            continue;
        }
        out.push(Game { name, source: "other", launch: hit.path.clone(), args: String::new(), icon: hit.path });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steam_icon_uris_are_numeric_and_unambiguous() {
        assert_eq!(steam_uri_id("steam://rungameid/1234"), Some("1234"));
        assert_eq!(steam_uri_id("STEAM://Run/1234/"), Some("1234"));
        for bad in ["steam://run/0", "steam://run/", "steam://run/+1", "steam://run/1//", "steam://run/1/../2",
                    "steam://run/18446744073709551616", "steam://open/library", "steam://run/3?x", "https://example.invalid/123"] {
            assert!(steam_uri_id(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn steam_icon_resources_handle_indices_and_reject_network_paths() {
        let path = r"C:\Games, Inc\Box Game\Game.exe";
        assert_eq!(display_icon(&format!("\"{path}\", -24")), (path.into(), -24));
        assert_eq!(display_icon(&format!("{path},0")), (path.into(), 0));
        assert_eq!(display_icon(&format!("\"{path}\"")), (path.into(), 0));
        for bad in [r"\\server\share\game.ico", "https://example.invalid/x.png", "game.ico", r"C:\game.ico:stream.png"] {
            assert!(steam_resource(bad, 0).is_none(), "{bad}");
        }
        let exe = app_search::clean_app_path(r"%WINDIR%\explorer.exe");
        assert_eq!(steam_resource(&exe, 0).as_deref(), Some(exe.as_str()));
        assert_eq!(steam_resource(&exe, -24), Some(format!("index:-24|{exe}")));
    }

    #[test]
    fn steam_running_icons_use_the_game_folder_only_for_game_binaries() {
        let dir = r"f:\library\steamapps\common\my game";
        assert_eq!(steam_game_folder("F:/Library/SteamApps/Common/My Game/bin/Win64/Main.exe").as_deref(), Some(dir));
        for file in ["UnityCrashHandler64.exe", "CrashReportClient.exe", "Uninstall.exe", "Steam.exe",
                     "GameLauncher.exe", "GameHelper.exe", "Tools/map.exe", "EasyAntiCheat/service.exe"] {
            assert!(steam_game_folder(&format!(r"{dir}\{file}")).is_none(), "{file}");
        }
        assert!(steam_game_folder(r"C:\Programs\Main.exe").is_none());
    }

    #[test]
    fn steam_cached_icons_skip_stale_files_and_non_icon_art() {
        let temp = std::env::temp_dir().join(format!("sable-game-icons-{}", std::process::id()));
        let cache = temp.join(r"appcache\librarycache");
        let dir = cache.join("123");
        std::fs::create_dir_all(&dir).unwrap();
        let header = dir.join("header.jpg");
        let hashed = dir.join("7807d6dcd71d8161465619b4f041794b0353a6d0.jpg");
        let legacy = cache.join("123_icon.png");
        let icon = image::RgbaImage::from_pixel(32, 32, image::Rgba([4, 10, 30, 255]));
        icon.save_with_format(&header, image::ImageFormat::Png).unwrap();
        std::fs::write(&hashed, b"expired game icon metadata").unwrap();
        assert!(cached_steam_icon(&temp, "123").is_none());
        icon.save(&legacy).unwrap();
        assert_eq!(cached_steam_icon(&temp, "123"), Some(format!("file:{}", legacy.display())));
        std::fs::remove_dir_all(temp).unwrap();
    }

    #[test]
    fn valve_and_riot_files_parse() {
        let acf = "\"AppState\"\n{\n\t\"appid\"\t\t\"714010\"\n\t\"name\"\t\t\"Aimlabs\"\n\t\"StateFlags\"\t\t\"4\"\n}";
        assert_eq!(vdf_value(acf, "appid").as_deref(), Some("714010"));
        assert_eq!(vdf_value(acf, "name").as_deref(), Some("Aimlabs"));
        assert_eq!(vdf_value(acf, "stateflags").as_deref(), Some("4"));
        let vdf = "\"libraryfolders\"\n{\n\t\"0\"\n\t{\n\t\t\"path\"\t\t\"C:\\\\Program Files (x86)\\\\Steam\"\n\t}\n\t\"1\"\n\t{\n\t\t\"path\"\t\t\"D:\\\\SteamLibrary\"\n\t}\n}";
        assert_eq!(vdf_paths(vdf), vec![r"C:\Program Files (x86)\Steam".to_string(), r"D:\SteamLibrary".to_string()]);
        let yaml = "product_install_full_path: \"C:/Riot Games/VALORANT/live\"\nproduct_install_root: \"C:/Riot Games\"";
        assert_eq!(yaml_value(yaml, "product_install_full_path").as_deref(), Some("C:/Riot Games/VALORANT/live"));
        assert!(game_exe("faar.exe") && !game_exe("unitycrashhandler64.exe") && !game_exe("readme.txt"));
        assert!(steam_small_icon("7807d6dcd71d8161465619b4f041794b0353a6d0.jpg") && !steam_small_icon("header.jpg") && !steam_small_icon("library_600x900.jpg"));
        assert!(skipped("Steamworks Common Redistributables") && skipped("Rockstar Games Launcher") && !skipped("VALORANT"));
    }

    #[test]
    fn added_apps_join_the_games_once() {
        let dir = std::env::temp_dir().join(format!("sable-dock-games-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Db::open_file(&dir.join("t.db")).unwrap();
        let exe = r"C:\Windows\explorer.exe";
        add(&db, exe, None).unwrap();
        assert_eq!(added(&db), [("explorer".to_string(), exe.to_string())]);
        remove(&db, exe, "").unwrap();
        assert!(added(&db).is_empty() && hidden_count(&db) == 0);
        remove(&db, "riot.exe", "--launch-product=valorant").unwrap();
        assert!(hidden(&db).contains(&key("Riot.exe", "--launch-product=valorant")) && !hidden(&db).contains(&key("riot.exe", "--launch-product=lol")));
        restore(&db).unwrap();
        assert_eq!(hidden_count(&db), 0);
        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
        let g = |n: &str, l: &str| Game { name: n.into(), source: "other", launch: l.into(), args: String::new(), icon: String::new() };
        let all = with_added(vec![g("Zelda", "C:\\z.lnk")], vec![("Blender".into(), "C:\\b.exe".into()), ("Z".into(), "c:\\Z.LNK".into())]);
        let got: Vec<(&str, &str)> = all.iter().map(|g| (g.name.as_str(), g.source)).collect();
        assert_eq!(got, [("Blender", "app"), ("Zelda", "other")]);
        assert!(program(r"C:\Windows\explorer.exe"));
        for bad in [r"C:\Windows\win.ini", r"C:\no\such.exe", r"\\server\share\x.exe", "calc.exe"] {
            assert!(!program(bad), "{bad}");
        }
    }

    /// The games on this PC. `cargo test --release -p sable-core live_games -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_games() {
        let t = Instant::now();
        let games = list();
        for g in &games {
            println!("{:6} {} | {} {} | {}", g.source, g.name, g.launch, g.args, g.icon);
        }
        println!("{} games in {:?}", games.len(), t.elapsed());
    }
}
