//! Epic (`%ProgramData%\Epic\EpicGamesLauncher\Data\Manifests\*.item`), GOG and Ubisoft
//! Connect (32-bit HKLM keys).

use super::{exe_base, Misses, RawEntry, SourceOut};
use crate::core::apps::env::{AppEnv, AppFolder, Hive, RegView};
use crate::core::apps::AppSource;

pub const EPIC_MANIFESTS: &str = r"Epic\EpicGamesLauncher\Data\Manifests";
pub const GOG_KEY: &str = r"SOFTWARE\GOG.com\Games";
pub const UBISOFT_KEY: &str = r"SOFTWARE\Ubisoft\Launcher\Installs";
const MAX_ITEM_BYTES: u64 = 4 * 1024 * 1024;

pub fn epic(env: &dyn AppEnv) -> SourceOut {
    let Some(pd) = env.folder(AppFolder::ProgramData) else {
        return SourceOut::failed("ProgramData를 찾지 못함");
    };
    let dir = pd.join(EPIC_MANIFESTS);
    let items = match env.list_dir(&dir) {
        Ok(Some(i)) => i,
        Ok(None) => return SourceOut::absent(),
        Err(e) => return SourceOut::failed(e),
    };
    let mut misses = Misses::default();
    let mut entries = Vec::new();
    for item in items {
        if item.is_dir || !item.name.to_lowercase().ends_with(".item") {
            continue;
        }
        let path = dir.join(&item.name);
        let bytes = match env.read_file(&path, MAX_ITEM_BYTES) {
            Ok(Some(b)) => b,
            Ok(None) => continue,
            Err(e) => {
                misses.add(e);
                continue;
            }
        };
        // serde_json limits nesting (128), so a hostile file is an error, not a stack overflow.
        let v: serde_json::Value = match serde_json::from_slice(&bytes) {
            Ok(v) => v,
            Err(e) => {
                misses.add(format!("{}: {e}", item.name));
                continue;
            }
        };
        let field = |k: &str| {
            v.get(k)
                .and_then(|x| x.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
        };
        let Some(name) = field("DisplayName").or(field("AppName")) else {
            misses.add(format!("{}: 이름 없음", item.name));
            continue;
        };
        let mut e = RawEntry::new(AppSource::Epic, name);
        if let Some(a) = field("AppName") {
            e.tokens.push(a.to_string());
        }
        if let Some(loc) = field("InstallLocation") {
            e.dirs.push(loc.to_string());
        }
        if let Some(exe) = field("LaunchExecutable").and_then(exe_base) {
            e.exe_names.push(exe);
        }
        entries.push(e);
    }
    SourceOut {
        state: misses.state(),
        entries,
        dropped: 0,
    }
}

/// A launcher that lists each game as a subkey with values.
fn keyed(
    env: &dyn AppEnv,
    source: AppSource,
    key: &str,
    read: impl Fn(&dyn Fn(&str) -> Option<String>, &str) -> Option<RawEntry>,
) -> SourceOut {
    // `WOW6432Node`: these launchers are 32-bit.
    let view = RegView::Bits32;
    let names = match env.reg_subkeys(Hive::LocalMachine, view, key) {
        Ok(Some(n)) => n,
        Ok(None) => return SourceOut::absent(),
        Err(e) => return SourceOut::failed(e),
    };
    let mut misses = Misses::default();
    let mut entries = Vec::new();
    for name in names {
        let values = match env.reg_values(Hive::LocalMachine, view, &format!(r"{key}\{name}")) {
            Ok(Some(v)) => v,
            Ok(None) => continue,
            Err(e) => {
                misses.add(format!("{name}: {e}"));
                continue;
            }
        };
        let get = |k: &str| -> Option<String> {
            values
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case(k))
                .and_then(|(_, v)| v.text())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        };
        match read(&get, &name) {
            Some(mut e) => {
                e.source = source;
                entries.push(e);
            }
            None => misses.add(format!("{name}: 경로 없음")),
        }
    }
    SourceOut {
        state: misses.state(),
        entries,
        dropped: 0,
    }
}

fn last_component(path: &str) -> Option<String> {
    path.trim_end_matches(['\\', '/'])
        .rsplit(['\\', '/'])
        .next()
        .filter(|s| !s.is_empty() && !s.ends_with(':'))
        .map(str::to_string)
}

pub fn gog(env: &dyn AppEnv) -> SourceOut {
    keyed(env, AppSource::Gog, GOG_KEY, |get, key| {
        let path = get("path");
        let name = get("gameName").or_else(|| path.as_deref().and_then(last_component))?;
        let mut e = RawEntry::new(AppSource::Gog, name);
        e.tokens.push(key.to_string());
        if let Some(p) = path {
            e.dirs.push(p);
        }
        if let Some(x) = get("exe").and_then(|x| exe_base(&x)) {
            e.exe_names.push(x);
        }
        Some(e)
    })
}

pub fn ubisoft(env: &dyn AppEnv) -> SourceOut {
    keyed(env, AppSource::Ubisoft, UBISOFT_KEY, |get, key| {
        let dir = get("InstallDir")?;
        let mut e = RawEntry::new(AppSource::Ubisoft, last_component(&dir)?);
        e.tokens.push(key.to_string());
        e.dirs.push(dir.replace('/', "\\"));
        Some(e)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::apps::env::fake::FakeAppEnv;
    use crate::core::apps::env::RegValue;
    use crate::core::apps::SourceState;
    use std::path::PathBuf;

    #[test]
    fn apps_epic_manifests() {
        let mut env = FakeAppEnv::new();
        assert!(matches!(epic(&env).state, SourceState::Failed(_)));
        env.folders
            .insert(AppFolder::ProgramData, PathBuf::from(r"C:\ProgramData"));
        assert_eq!(epic(&env).state, SourceState::Absent);
        let dir = format!(r"C:\ProgramData\{EPIC_MANIFESTS}");
        env.file(
            format!(r"{dir}\A.item"),
            br#"{"DisplayName":"Fortnite","AppName":"Fortnite","InstallLocation":"D:\\Epic\\Fortnite","LaunchExecutable":"FortniteGame/Binaries/Win64/FortniteLauncher.exe"}"#.to_vec(),
        );
        env.file(format!(r"{dir}\notes.txt"), b"x".to_vec());
        let out = epic(&env);
        assert_eq!(out.state, SourceState::Ok);
        assert_eq!(out.entries[0].dirs, [r"D:\Epic\Fortnite"]);
        assert_eq!(out.entries[0].exe_names, ["FortniteLauncher"]);
        env.file(format!(r"{dir}\B.item"), br#"{"DisplayName": "#.to_vec());
        let deep = "[".repeat(10_000);
        env.file(format!(r"{dir}\C.item"), deep.into_bytes());
        let out = epic(&env);
        assert!(matches!(&out.state, SourceState::Partial(w) if w.contains("외 1건")));
        assert_eq!(out.entries.len(), 1);
    }

    #[test]
    fn apps_gog_and_ubisoft_keys() {
        let mut env = FakeAppEnv::new();
        assert_eq!(gog(&env).state, SourceState::Absent);
        assert_eq!(ubisoft(&env).state, SourceState::Absent);
        let (lm, v32) = (Hive::LocalMachine, RegView::Bits32);
        let sz = |s: &str| RegValue::Sz(s.into());
        env.value(
            lm,
            v32,
            &format!(r"{GOG_KEY}\1207"),
            "gameName",
            sz("The Witcher"),
        );
        env.value(
            lm,
            v32,
            &format!(r"{GOG_KEY}\1207"),
            "path",
            sz(r"C:\GOG Games\The Witcher"),
        );
        env.value(
            lm,
            v32,
            &format!(r"{GOG_KEY}\1207"),
            "exe",
            sz(r"C:\GOG Games\The Witcher\witcher.exe"),
        );
        env.value(
            lm,
            v32,
            &format!(r"{UBISOFT_KEY}\635"),
            "InstallDir",
            sz("D:/Ubisoft/Far Cry 5/"),
        );
        env.key(lm, v32, &format!(r"{UBISOFT_KEY}\999"));
        let g = gog(&env);
        assert_eq!(g.state, SourceState::Ok);
        assert_eq!(g.entries[0].name, "The Witcher");
        assert_eq!(g.entries[0].exe_names, ["witcher"]);
        let u = ubisoft(&env);
        assert!(matches!(&u.state, SourceState::Partial(w) if w.contains("999")));
        assert_eq!(u.entries[0].name, "Far Cry 5");
        assert_eq!(u.entries[0].dirs, [r"D:\Ubisoft\Far Cry 5\"]);
        assert_eq!(u.entries[0].source, AppSource::Ubisoft);
        env.fail_key(lm, v32, GOG_KEY, "거부");
        assert!(matches!(gog(&env).state, SourceState::Failed(_)));
    }
}
