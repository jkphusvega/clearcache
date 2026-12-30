//! Steam: `HKCU\Software\Valve\Steam\SteamPath` → `steamapps\libraryfolders.vdf` → every
//! library's `appmanifest_*.acf`. A library that cannot be listed (a drive not connected)
//! makes the source partial, and "설치 흔적 없음" stops (조심할 점 10).

use std::path::{Path, PathBuf};

use super::{Misses, RawEntry, SourceOut};
use crate::core::apps::env::{AppEnv, Hive, RegView};
use crate::core::apps::vdf::{self, Vdf};
use crate::core::apps::AppSource;

pub const KEY: &str = r"Software\Valve\Steam";

fn read_vdf(env: &dyn AppEnv, path: &Path) -> Result<Option<Vdf>, String> {
    let Some(bytes) = env.read_file(path, vdf::MAX_BYTES)? else {
        return Ok(None);
    };
    let text = String::from_utf8_lossy(&bytes);
    vdf::parse(&text)
        .map(Some)
        .map_err(|e| format!("{}: {e}", path.display()))
}

pub fn collect(env: &dyn AppEnv) -> SourceOut {
    let values = match env.reg_values(Hive::CurrentUser, RegView::Bits64, KEY) {
        Ok(Some(v)) => v,
        Ok(None) => return SourceOut::absent(),
        Err(e) => return SourceOut::failed(e),
    };
    let Some(steam) = values
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("SteamPath"))
        .and_then(|(_, v)| v.text())
        .map(|s| PathBuf::from(s.trim().replace('/', "\\")))
        .filter(|p| p.is_absolute())
    else {
        return SourceOut::absent();
    };
    let steamapps = steam.join("steamapps");
    // A leftover registry value with no Steam folder: no game can be installed through it.
    match env.list_dir(&steamapps) {
        Ok(Some(_)) => {}
        Ok(None) => return SourceOut::absent(),
        Err(e) => return SourceOut::failed(e),
    }
    let mut misses = Misses::default();
    let mut libraries = vec![steam.clone()];
    match read_vdf(env, &steamapps.join("libraryfolders.vdf")) {
        Ok(Some(v)) => {
            let folders = v.get("libraryfolders").or_else(|| v.get("LibraryFolders"));
            for (_, lib) in folders.map(Vdf::items).unwrap_or_default() {
                // Old format: `"1" "E:\\SteamLibrary"`; new: `"1" { "path" "…" }`.
                let path = lib.str().or_else(|| lib.get("path").and_then(Vdf::str));
                if let Some(p) = path.map(|p| PathBuf::from(p.replace('/', "\\"))) {
                    if p.is_absolute()
                        && !libraries
                            .iter()
                            .any(|l| crate::core::paths::same_path(l, &p))
                    {
                        libraries.push(p);
                    }
                }
            }
        }
        Ok(None) => {}
        Err(e) => misses.add(e),
    }
    let mut entries = Vec::new();
    for lib in libraries {
        let apps = lib.join("steamapps");
        let items = match env.list_dir(&apps) {
            Ok(Some(i)) => i,
            Ok(None) => {
                misses.add(format!("라이브러리 {} 연결 안 됨", lib.display()));
                continue;
            }
            Err(e) => {
                misses.add(format!("라이브러리 {}: {e}", lib.display()));
                continue;
            }
        };
        for item in items {
            let lower = item.name.to_lowercase();
            if item.is_dir || !lower.starts_with("appmanifest_") || !lower.ends_with(".acf") {
                continue;
            }
            let acf = match read_vdf(env, &apps.join(&item.name)) {
                Ok(Some(v)) => v,
                Ok(None) => continue,
                Err(e) => {
                    misses.add(e);
                    continue;
                }
            };
            let Some(state) = acf.get("AppState") else {
                misses.add(format!("{}: AppState 없음", item.name));
                continue;
            };
            let field = |k: &str| state.get(k).and_then(Vdf::str).map(str::trim);
            let installdir = field("installdir").filter(|s| !s.is_empty());
            let name = field("name").filter(|s| !s.is_empty()).or(installdir);
            let Some(name) = name else {
                misses.add(format!("{}: 이름 없음", item.name));
                continue;
            };
            let mut e = RawEntry::new(AppSource::Steam, name);
            if let Some(dir) = installdir {
                e.tokens.push(dir.to_string());
                e.dirs
                    .push(apps.join("common").join(dir).to_string_lossy().into_owned());
            }
            entries.push(e);
        }
    }
    SourceOut {
        state: misses.state(),
        entries,
        dropped: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::apps::env::fake::FakeAppEnv;
    use crate::core::apps::env::RegValue;
    use crate::core::apps::SourceState;

    fn steam_env() -> FakeAppEnv {
        let mut env = FakeAppEnv::new();
        env.value(
            Hive::CurrentUser,
            RegView::Bits64,
            KEY,
            "SteamPath",
            RegValue::Sz("c:/program files (x86)/steam".into()),
        );
        env.file(
            r"c:\program files (x86)\steam\steamapps\libraryfolders.vdf",
            br#""libraryfolders" { "0" { "path" "C:\\Program Files (x86)\\Steam" } "1" { "path" "E:\\SteamLibrary" } }"#.to_vec(),
        );
        env.file(
            r"c:\program files (x86)\steam\steamapps\appmanifest_10.acf",
            br#""AppState" { "appid" "10" "name" "Counter-Strike" "installdir" "Half-Life" }"#
                .to_vec(),
        );
        env.file(
            r"E:\SteamLibrary\steamapps\appmanifest_20.acf",
            br#""AppState" { "name" "Other Game" "installdir" "OtherGame" }"#.to_vec(),
        );
        env
    }

    #[test]
    fn apps_steam_reads_every_library() {
        let out = collect(&steam_env());
        assert_eq!(out.state, SourceState::Ok);
        let names: Vec<&str> = out.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["Counter-Strike", "Other Game"]);
        assert_eq!(
            out.entries[1].dirs,
            [r"E:\SteamLibrary\steamapps\common\OtherGame"]
        );
        assert_eq!(out.entries[0].tokens, ["Half-Life"]);
    }

    #[test]
    fn apps_steam_absent_and_partial_cases() {
        assert_eq!(collect(&FakeAppEnv::new()).state, SourceState::Absent);
        // A registry leftover without the Steam folder.
        let mut env = FakeAppEnv::new();
        env.value(
            Hive::CurrentUser,
            RegView::Bits64,
            KEY,
            "SteamPath",
            RegValue::Sz(r"C:\gone".into()),
        );
        assert_eq!(collect(&env).state, SourceState::Absent);

        // 조심할 점 10: a library on a drive not connected.
        let mut env = steam_env();
        env.fail_dir(r"E:\SteamLibrary\steamapps", "장치가 준비되지 않음");
        let out = collect(&env);
        assert!(matches!(&out.state, SourceState::Partial(w) if w.contains("E:\\SteamLibrary")));
        assert_eq!(out.entries.len(), 1);
        let mut env = steam_env();
        env.file(
            r"E:\SteamLibrary\steamapps\appmanifest_20.acf",
            br#""AppState" { "name" "#.to_vec(),
        );
        assert!(matches!(collect(&env).state, SourceState::Partial(_)));
        // A missing library folder (drive letter gone) is not "없음".
        let mut env = steam_env();
        env.file(
            r"c:\program files (x86)\steam\steamapps\libraryfolders.vdf",
            br#""libraryfolders" { "1" { "path" "F:\\Lib" } }"#.to_vec(),
        );
        assert!(
            matches!(&collect(&env).state, SourceState::Partial(w) if w.contains("연결 안 됨"))
        );
        // A broken libraryfolders.vdf.
        let mut env = steam_env();
        env.file(
            r"c:\program files (x86)\steam\steamapps\libraryfolders.vdf",
            br#""libraryfolders" {"#.to_vec(),
        );
        assert!(matches!(collect(&env).state, SourceState::Partial(_)));
    }
}
