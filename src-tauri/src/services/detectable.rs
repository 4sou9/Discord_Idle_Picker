use std::collections::HashSet;
use std::time::Duration;

use serde::Deserialize;

use crate::models::DetectableGame;

const DETECTABLE_URL: &str = "https://discord.com/api/v9/applications/detectable";

#[derive(Deserialize)]
struct RawApp {
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    aliases: Option<Vec<String>>,
    #[serde(default)]
    executables: Option<Vec<RawExecutable>>,
    #[serde(default)]
    third_party_skus: Option<Vec<RawSku>>,
}

#[derive(Deserialize)]
struct RawExecutable {
    #[serde(default)]
    name: String,
    #[serde(default)]
    os: Option<String>,
    #[serde(default)]
    is_launcher: Option<bool>,
}

#[derive(Deserialize)]
struct RawSku {
    #[serde(default)]
    distributor: Option<String>,
    #[serde(default)]
    id: Option<serde_json::Value>,
}

/// Blocking: downloads Discord's detectable list (~12.7MB) and trims it.
pub fn fetch() -> Result<Vec<DetectableGame>, String> {
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(120))
        .user_agent("DiscordIdlePicker")
        .build()
        .map_err(|e| e.to_string())?;
    let apps: Vec<serde_json::Value> = client
        .get(DETECTABLE_URL)
        .send()
        .and_then(|r| r.error_for_status())
        .map_err(|e| e.to_string())?
        .json()
        .map_err(|e| e.to_string())?;

    let games = trim(apps);
    if games.is_empty() {
        // Not a list this app understands; do not let it replace a working cache.
        return Err("no usable entries in the detectable list".into());
    }
    Ok(games)
}

/// Keeps the entries this app can start. Entries of an unexpected shape are skipped, so
/// one of them does not make the whole list unavailable.
fn trim(apps: Vec<serde_json::Value>) -> Vec<DetectableGame> {
    let mut seen = HashSet::new();
    let mut games = Vec::new();
    for app in apps.into_iter().filter_map(|v| serde_json::from_value::<RawApp>(v).ok()) {
        if app.name.trim().is_empty() || !seen.insert(app.id.clone()) {
            continue;
        }
        let exe_path = app.executables.as_deref().and_then(select_best_executable);
        let steam_app_id = app.third_party_skus.as_deref().and_then(steam_app_id);
        if exe_path.is_none() && steam_app_id.is_none() {
            continue;
        }
        games.push(DetectableGame {
            id: app.id,
            name: app.name,
            aliases: app.aliases.unwrap_or_default(),
            exe_path,
            steam_app_id,
        });
    }
    games.sort_by_cached_key(|g| g.name.to_lowercase());
    games
}

/// Spec §3.1: win32, not a `>` pattern, prefer non-launchers, then the shallowest
/// path, then the shortest name. Paths that cannot be created safely are skipped.
fn select_best_executable(executables: &[RawExecutable]) -> Option<String> {
    executables
        .iter()
        .filter(|e| e.os.as_deref() == Some("win32") && !e.name.starts_with('>'))
        .filter(|e| exe_path_components(&e.name).is_some())
        .min_by_key(|e| {
            (
                e.is_launcher.unwrap_or(false),
                e.name.matches('/').count(),
                e.name.chars().count(),
            )
        })
        .map(|e| e.name.clone())
}

fn steam_app_id(skus: &[RawSku]) -> Option<u32> {
    skus.iter()
        .filter(|s| s.distributor.as_deref() == Some("steam"))
        .find_map(|s| match s.id.as_ref()? {
            serde_json::Value::String(v) => v.parse().ok(),
            serde_json::Value::Number(v) => v.as_u64().and_then(|n| u32::try_from(n).ok()),
            _ => None,
        })
}

/// Splits a registered exe path (`dir/game.exe`) into components that are safe to
/// create under the runtime directory. The path comes from a remote API, so reject
/// anything that could escape the directory or that Windows would silently rename.
pub fn exe_path_components(path: &str) -> Option<Vec<&str>> {
    const FORBIDDEN: &str = "<>:\"\\|?*";
    let valid = |part: &&str| {
        !part.is_empty()
            && *part != "."
            && *part != ".."
            && !part.ends_with('.')
            && !part.ends_with(' ')
            && !is_device_name(part)
            && !part.chars().any(|c| c.is_control() || FORBIDDEN.contains(c))
    };
    let parts: Vec<&str> = path.split('/').collect();
    parts.iter().all(valid).then_some(parts)
}

/// `con`, `nul.exe`, ... open a device instead of a file on some Windows versions.
fn is_device_name(part: &str) -> bool {
    let stem = part.split('.').next().unwrap_or(part).trim_end().to_ascii_lowercase();
    matches!(stem.as_str(), "con" | "prn" | "aux" | "nul")
        || stem
            .strip_prefix("com")
            .or_else(|| stem.strip_prefix("lpt"))
            .is_some_and(|n| matches!(n.as_bytes(), [b'1'..=b'9']))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_malformed_entries() {
        let apps = serde_json::json!([
            { "id": 5, "name": "numeric id" },
            { "id": "1", "name": null },
            { "id": "2", "name": "Good", "executables": [{ "name": "good.exe", "os": "win32" }] },
            { "id": "3", "name": "Nothing to detect" }
        ]);
        let games = trim(serde_json::from_value(apps).unwrap());
        assert_eq!(games.iter().map(|g| g.id.as_str()).collect::<Vec<_>>(), ["2"]);
    }

    fn exe(name: &str, launcher: bool) -> RawExecutable {
        RawExecutable { name: name.into(), os: Some("win32".into()), is_launcher: Some(launcher) }
    }

    #[test]
    fn picks_shallowest_non_launcher() {
        let list = [exe("launcher.exe", true), exe("terraria/terraria.exe", false), exe("terraria.exe", false)];
        assert_eq!(select_best_executable(&list).as_deref(), Some("terraria.exe"));
    }

    #[test]
    fn rejects_unsafe_paths() {
        assert!(exe_path_components("../evil.exe").is_none());
        assert!(exe_path_components("c:/x.exe").is_none());
        assert!(exe_path_components("a\\b.exe").is_none());
        assert!(exe_path_components("dir//x.exe").is_none());
        assert!(exe_path_components("game/NUL.exe").is_none());
        assert!(exe_path_components("com1.exe").is_none());
        assert!(exe_path_components("command/console.exe").is_some());
        assert_eq!(exe_path_components("stardew valley/stardew valley.exe"), Some(vec!["stardew valley", "stardew valley.exe"]));
    }
}
