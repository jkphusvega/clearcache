//! Auxiliary sources: they only add "설치됨" evidence, so their failure is shown in the
//! summary and stops nothing (store apps, package managers, running programs), and the check
//! for launchers whose games this app cannot list.

use std::path::PathBuf;

use super::{exe_base, parent_dir, Misses, RawEntry, SourceOut};
use crate::core::apps::data::AppsData;
use crate::core::apps::env::{expand, AppEnv, AppFolder, Hive, RegView};
use crate::core::apps::{AppSource, SourceState};

pub const PACKAGES_KEY: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages";

/// `SpotifyAB.SpotifyMusic_1.2.3.0_x64__zpdnekdrzrea0` → `SpotifyAB.SpotifyMusic`.
fn package_name(full: &str) -> &str {
    full.split('_').next().unwrap_or(full)
}

/// Store apps from the package repository key (eng review C1: no WinRT).
pub fn store(env: &dyn AppEnv) -> SourceOut {
    let names = match env.reg_subkeys(Hive::CurrentUser, RegView::Bits64, PACKAGES_KEY) {
        Ok(Some(n)) => n,
        Ok(None) => return SourceOut::absent(),
        Err(e) => return SourceOut::failed(e),
    };
    let mut misses = Misses::default();
    let mut entries = Vec::new();
    for full in names {
        let pkg = package_name(&full).to_string();
        let display = match env.reg_values(
            Hive::CurrentUser,
            RegView::Bits64,
            &format!(r"{PACKAGES_KEY}\{full}"),
        ) {
            Ok(v) => v.and_then(|v| {
                v.iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case("DisplayName"))
                    .and_then(|(_, v)| v.text())
                    .map(str::trim)
                    // A resource reference (`@{…}`, `ms-resource:`) is not a name.
                    .filter(|s| !s.is_empty() && !s.starts_with('@') && !s.contains("ms-resource"))
                    .map(str::to_string)
            }),
            Err(e) => {
                misses.add(format!("{full}: {e}"));
                None
            }
        };
        let mut e = RawEntry::new(AppSource::Store, display.unwrap_or_else(|| pkg.clone()));
        // `Publisher.Product`: both halves are names to match.
        e.tokens
            .extend(pkg.split('.').filter(|s| !s.is_empty()).map(str::to_string));
        e.tokens.push(pkg);
        entries.push(e);
    }
    SourceOut {
        state: misses.state(),
        entries,
        dropped: 0,
    }
}

/// scoop (`%USERPROFILE%\scoop\apps`, `%SCOOP%\apps`), winget (`%LOCALAPPDATA%\Microsoft\
/// WinGet\Packages`), Chocolatey (`%ProgramData%\chocolatey\lib`): one app per folder.
pub fn package_managers(env: &dyn AppEnv) -> SourceOut {
    let mut roots: Vec<(PathBuf, bool)> = Vec::new();
    if let Some(p) = env.folder(AppFolder::Profile) {
        roots.push((p.join(r"scoop\apps"), true));
    }
    if let Some(p) = env.var("SCOOP") {
        roots.push((p.join("apps"), true));
    }
    if let Some(p) = env.folder(AppFolder::LocalAppData) {
        roots.push((p.join(r"Microsoft\WinGet\Packages"), true));
    }
    if let Some(p) = env.folder(AppFolder::ProgramData) {
        // A choco `lib` folder holds the package, not the app.
        roots.push((p.join(r"chocolatey\lib"), false));
    }
    let mut misses = Misses::default();
    let mut entries = Vec::new();
    let mut found = false;
    for (root, is_install) in roots {
        let items = match env.list_dir(&root) {
            Ok(Some(i)) => i,
            Ok(None) => continue,
            Err(e) => {
                misses.add(e);
                continue;
            }
        };
        found = true;
        for item in items.into_iter().filter(|i| i.is_dir) {
            // winget: `Git.Git_Microsoft.Winget.Source_8wekyb3d8bbwe`.
            let id = package_name(&item.name).to_string();
            let name = id.rsplit('.').next().unwrap_or(&id).to_string();
            let mut e = RawEntry::new(AppSource::PackageManagers, name);
            e.tokens.push(id);
            if is_install {
                e.dirs
                    .push(root.join(&item.name).to_string_lossy().into_owned());
            }
            entries.push(e);
        }
    }
    let state = match misses.state() {
        SourceState::Ok if !found => SourceState::Absent,
        s => s,
    };
    SourceOut {
        state,
        entries,
        dropped: 0,
    }
}

/// Running programs: a portable app that is open right now.
pub fn processes(env: &dyn AppEnv) -> SourceOut {
    let list = match env.processes() {
        Ok(l) => l,
        Err(e) => return SourceOut::failed(e),
    };
    let mut entries: Vec<RawEntry> = Vec::new();
    for p in list {
        let s = p.to_string_lossy();
        let (Some(base), Some(dir)) = (exe_base(&s), parent_dir(&s)) else {
            continue;
        };
        if entries.iter().any(|e| e.dirs.first() == Some(&dir)) {
            continue;
        }
        let mut e = RawEntry::new(AppSource::Processes, base.clone());
        e.exe_names.push(base);
        e.dirs.push(dir);
        entries.push(e);
    }
    SourceOut {
        state: SourceState::Ok,
        entries,
        dropped: 0,
    }
}

/// Launchers on this machine whose games cannot be listed (Battle.net): "설치 흔적 없음" then
/// says which ones were not checked.
pub fn unsupported_launchers(env: &dyn AppEnv, data: &AppsData) -> Vec<String> {
    data.unsupported_launchers
        .iter()
        .filter(|l| {
            l.paths.iter().any(|p| {
                expand(env, p)
                    .map(PathBuf::from)
                    // A folder that cannot be listed may be there: say it was not checked.
                    .is_some_and(|p| !matches!(env.list_dir(&p), Ok(None)))
            })
        })
        .map(|l| l.name.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::apps::data;
    use crate::core::apps::env::fake::FakeAppEnv;
    use crate::core::apps::env::RegValue;

    #[test]
    fn apps_store_packages_from_the_registry() {
        let mut env = FakeAppEnv::new();
        assert_eq!(store(&env).state, SourceState::Absent);
        let (cu, v) = (Hive::CurrentUser, RegView::Bits64);
        let spotify = format!(r"{PACKAGES_KEY}\SpotifyAB.SpotifyMusic_1.2.3.0_x64__zpdnekdrzrea0");
        env.value(
            cu,
            v,
            &spotify,
            "DisplayName",
            RegValue::Sz("Spotify Music".into()),
        );
        let calc = format!(r"{PACKAGES_KEY}\Microsoft.WindowsCalculator_11.0_x64__8wekyb3d8bbwe");
        env.value(
            cu,
            v,
            &calc,
            "DisplayName",
            RegValue::Sz("@{Microsoft.WindowsCalculator?ms-resource://x}".into()),
        );
        let out = store(&env);
        assert_eq!(out.state, SourceState::Ok);
        let s = out
            .entries
            .iter()
            .find(|e| e.name == "Spotify Music")
            .unwrap();
        assert!(s.tokens.contains(&"SpotifyMusic".to_string()));
        assert!(out
            .entries
            .iter()
            .any(|e| e.name == "Microsoft.WindowsCalculator"));
    }

    #[test]
    fn apps_package_managers_and_processes() {
        let mut env = FakeAppEnv::new();
        env.folders
            .insert(AppFolder::Profile, PathBuf::from(r"C:\Users\me"));
        env.folders.insert(
            AppFolder::LocalAppData,
            PathBuf::from(r"C:\Users\me\AppData\Local"),
        );
        assert_eq!(package_managers(&env).state, SourceState::Absent);
        env.dir(r"C:\Users\me\scoop\apps\ripgrep");
        env.dir(r"C:\Users\me\AppData\Local\Microsoft\WinGet\Packages\Git.Git_Microsoft.Winget.Source_8wekyb3d8bbwe");
        let out = package_managers(&env);
        assert_eq!(out.state, SourceState::Ok);
        assert!(out
            .entries
            .iter()
            .any(|e| e.name == "ripgrep" && e.dirs == [r"C:\Users\me\scoop\apps\ripgrep"]));
        assert!(out
            .entries
            .iter()
            .any(|e| e.name == "Git" && e.tokens == ["Git.Git"]));

        env.processes = vec![
            PathBuf::from(r"C:\Tools\Portable\tool.exe"),
            PathBuf::from(r"C:\Tools\Portable\helper.exe"),
            PathBuf::from("System"),
        ];
        let out = processes(&env);
        assert_eq!(out.entries.len(), 1);
        assert_eq!(out.entries[0].dirs, [r"C:\Tools\Portable"]);
        env.processes_error = Some("거부".into());
        assert!(matches!(processes(&env).state, SourceState::Failed(_)));
    }

    #[test]
    fn apps_unsupported_launchers_are_detected() {
        let d = data::builtin().data.unwrap();
        let mut env = FakeAppEnv::new();
        env.vars
            .insert("ProgramData".into(), PathBuf::from(r"C:\ProgramData"));
        assert!(unsupported_launchers(&env, &d).is_empty());
        env.dir(r"C:\ProgramData\Battle.net");
        env.dir(r"C:\ProgramData\Riot Games");
        env.fail_dir(r"C:\ProgramData\EA Desktop", "거부");
        assert_eq!(
            unsupported_launchers(&env, &d),
            ["Battle.net", "EA app", "Riot"]
        );
    }
}
