//! `rules/apps.json`: the built-in lists the leftover app data check uses (vendor folders,
//! folders never taken as candidates, names too generic to match, alias pairs, launchers it
//! cannot read, save file patterns). When it cannot be read the whole feature is off: no
//! annotation, exactly as before M4b (fail closed, like the rules file, audit C-2).

use serde::Deserialize;
use std::sync::Arc;

pub const APPS_SCHEMA: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Launcher {
    pub name: String,
    /// `%VAR%\rest`: where the launcher is when installed.
    pub paths: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavePatterns {
    /// A file or folder whose name holds one of these (case-insensitive).
    pub name_contains: Vec<String>,
    /// `.sav`: lowercase, with the dot.
    pub exts: Vec<String>,
    /// A folder with one of these names: everything in it counts.
    pub folders: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppsData {
    pub schema: u32,
    pub version: u32,
    /// Where the lists come from (shown nowhere; kept for whoever edits them).
    pub source: String,
    pub vendor_containers: Vec<String>,
    pub skip: Vec<String>,
    pub generic: Vec<String>,
    /// Each group: names that stand for the same company or app (`Nexon`, `넥슨`).
    pub aliases: Vec<Vec<String>>,
    pub unsupported_launchers: Vec<Launcher>,
    pub save_patterns: SavePatterns,
}

/// Parses and checks the file. Any problem fails the whole file.
pub fn parse(json: &str) -> Result<AppsData, String> {
    let d: AppsData = serde_json::from_str(json).map_err(|e| format!("읽지 못함: {e}"))?;
    if d.schema != APPS_SCHEMA {
        return Err(format!("지원하지 않는 schema {}", d.schema));
    }
    let blank = |v: &[String]| v.iter().any(|s| s.trim().is_empty());
    if blank(&d.vendor_containers) || blank(&d.skip) || blank(&d.generic) {
        return Err("빈 이름".into());
    }
    if d.aliases.iter().any(|g| g.len() < 2 || blank(g)) {
        return Err("별칭 묶음은 빈 이름 없이 둘 이상".into());
    }
    for l in &d.unsupported_launchers {
        if l.name.trim().is_empty() || l.paths.is_empty() {
            return Err("런처 이름과 경로가 필요함".into());
        }
        if l.paths
            .iter()
            .any(|p| !p.starts_with('%') || !p.contains("%\\"))
        {
            return Err(format!("{}: 경로는 %VAR%\\경로 형식만 됨", l.name));
        }
    }
    let s = &d.save_patterns;
    if blank(&s.name_contains) || blank(&s.folders) {
        return Err("세이브 패턴에 빈 이름".into());
    }
    if s.exts
        .iter()
        .any(|e| !e.starts_with('.') || e.len() < 2 || *e != e.to_lowercase())
    {
        return Err("세이브 확장자는 점으로 시작하는 소문자".into());
    }
    Ok(d)
}

/// What the scan gets: the lists, or why the feature is off.
#[derive(Debug, Clone)]
pub struct LoadedApps {
    pub data: Option<Arc<AppsData>>,
    pub failed: Option<String>,
}

pub fn load(json: &str) -> LoadedApps {
    match parse(json) {
        Ok(d) => LoadedApps {
            data: Some(Arc::new(d)),
            failed: None,
        },
        Err(e) => LoadedApps {
            data: None,
            failed: Some(format!("앱 데이터 목록(apps.json)을 {e}")),
        },
    }
}

/// The `apps.json` compiled into the app.
pub fn builtin() -> LoadedApps {
    load(include_str!("../../../rules/apps.json"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apps_builtin_json_parses() {
        let l = builtin();
        assert_eq!(l.failed, None);
        let d = l.data.expect("built-in apps.json");
        assert!(d.version >= 1);
        assert!(
            d.skip.iter().any(|s| s == "ClearCache"),
            "never its own folder"
        );
        assert!(
            d.generic.iter().any(|s| s == "Unity"),
            "engine folders are not game data"
        );
    }

    /// L1: a file that cannot be read turns the whole feature off, with the reason.
    #[test]
    fn apps_unreadable_data_turns_the_feature_off() {
        for bad in [
            "",
            "{",
            r#"{"schema": 2}"#,
            &include_str!("../../../rules/apps.json").replace("\"schema\": 1", "\"schema\": 9"),
            &include_str!("../../../rules/apps.json")
                .replace("\"version\"", "\"extra\": 1, \"version\""),
            &include_str!("../../../rules/apps.json")
                .replace("[\"Nexon\", \"넥슨\"]", "[\"Nexon\"]"),
            &include_str!("../../../rules/apps.json").replace("\".sav\"", "\"SAV\""),
            &include_str!("../../../rules/apps.json")
                .replace("%ProgramData%\\\\Riot Games", "C:\\\\Riot"),
        ] {
            let l = load(bad);
            assert!(l.data.is_none(), "must be off: {bad:.60}");
            assert!(l.failed.is_some_and(|e| e.contains("apps.json")));
        }
    }
}
