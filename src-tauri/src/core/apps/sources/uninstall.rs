//! `...\CurrentVersion\Uninstall` in HKLM and HKCU, each in both registry views.

use super::{command_program, exe_base, is_launcher, parent_dir, Misses, RawEntry, SourceOut};
use crate::core::apps::env::{expand, AppEnv, Hive, RegValue, VIEWS};
use crate::core::apps::{names, AppSource, SourceState};

pub const KEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";

/// A key a launcher names after itself and the game's id (`Steam App 1085660`,
/// `Uplay Install 635`): the name says "steam", not which game, so it is not one of its names
/// (L8: the Steam folder read as Destiny 2's).
fn launcher_key(name: &str) -> bool {
    let lower = name.to_lowercase();
    ["steam app ", "uplay install "].iter().any(|p| {
        lower
            .strip_prefix(p)
            .is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
    })
}

pub fn collect(env: &dyn AppEnv) -> SourceOut {
    let mut entries = Vec::new();
    let mut misses = Misses::default();
    let mut dropped = 0;
    let mut roots_read = 0;
    let mut seen_user: Vec<String> = Vec::new();
    for hive in [Hive::LocalMachine, Hive::CurrentUser] {
        for view in VIEWS {
            let names = match env.reg_subkeys(hive, view, KEY) {
                Ok(Some(n)) => n,
                Ok(None) => {
                    roots_read += 1;
                    continue;
                }
                Err(e) => {
                    misses.add(format!("{hive:?} {view:?}: {e}"));
                    continue;
                }
            };
            roots_read += 1;
            for name in names {
                // HKCU\Software is one key in both views: read each app once.
                if hive == Hive::CurrentUser {
                    if seen_user.iter().any(|s| s.eq_ignore_ascii_case(&name)) {
                        continue;
                    }
                    seen_user.push(name.clone());
                }
                let path = format!(r"{KEY}\{name}");
                let values = match env.reg_values(hive, view, &path) {
                    Ok(Some(v)) => v,
                    Ok(None) => continue, // removed while reading
                    Err(e) => {
                        misses.add(format!("{name}: {e}"));
                        continue;
                    }
                };
                let get = |n: &str| {
                    values
                        .iter()
                        .find(|(k, _)| k.eq_ignore_ascii_case(n))
                        .map(|(_, v)| v)
                };
                let text = |n: &str| -> Option<String> {
                    let v = get(n)?;
                    let s = match v {
                        RegValue::ExpandSz(s) => expand(env, s)?,
                        RegValue::Sz(s) => s.clone(),
                        _ => return None,
                    };
                    let s = s.trim().to_string();
                    (!s.is_empty()).then_some(s)
                };
                let display = text("DisplayName").and_then(|d| {
                    if d.starts_with('@') {
                        env.reg_mui(hive, view, &path, "DisplayName")
                    } else {
                        Some(d)
                    }
                });
                // An empty `Steam App <id>` key (L8: one in the 64-bit view) would go by its
                // key name, which says "steam". Nothing in it names the game.
                if display.is_none() && launcher_key(&name) {
                    continue;
                }
                let mut e = RawEntry::new(
                    AppSource::Uninstall,
                    display.clone().unwrap_or_else(|| name.clone()),
                );
                e.publisher = text("Publisher");
                if !launcher_key(&name) {
                    e.tokens.push(name.clone());
                }
                // A path value that does not expand is dropped, never guessed.
                for (field, is_command) in [
                    ("InstallLocation", false),
                    ("DisplayIcon", true),
                    ("UninstallString", true),
                ] {
                    let raw = match get(field) {
                        None => continue,
                        Some(v) => v,
                    };
                    let Some(value) = text(field) else {
                        if raw.text().is_some_and(|t| !t.trim().is_empty()) {
                            dropped += 1;
                        }
                        continue;
                    };
                    if is_command {
                        let Some(program) = command_program(&value) else {
                            continue;
                        };
                        let base = exe_base(&program);
                        // `Steam App 1085660` uninstalls through steam.exe: not Destiny's name
                        // or folder. The launcher's own entry keeps them.
                        if base
                            .as_deref()
                            .is_some_and(|b| is_launcher(b) && !names::same_app(b, &e.name))
                        {
                            continue;
                        }
                        if let Some(base) = base {
                            e.exe_names.push(base);
                        }
                        if let Some(dir) = parent_dir(&program) {
                            e.dirs.push(dir);
                        }
                    } else {
                        e.dirs.push(value.trim_matches('"').to_string());
                    }
                }
                entries.push(e);
            }
        }
    }
    let state = if roots_read == 0 {
        SourceState::Failed(match misses.state() {
            SourceState::Partial(why) => why,
            _ => "읽지 못함".into(),
        })
    } else {
        misses.state()
    };
    SourceOut {
        state,
        entries,
        dropped,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::apps::env::fake::FakeAppEnv;
    use crate::core::apps::env::RegView;
    use std::path::PathBuf;

    fn sz(s: &str) -> RegValue {
        RegValue::Sz(s.into())
    }

    #[test]
    fn apps_uninstall_reads_both_views_and_both_hives() {
        let mut env = FakeAppEnv::new();
        let lm = Hive::LocalMachine;
        let k64 = format!(r"{KEY}\Game64");
        env.value(lm, RegView::Bits64, &k64, "DisplayName", sz("Game 64"));
        env.value(
            lm,
            RegView::Bits64,
            &k64,
            "InstallLocation",
            sz(r#""D:\Games\G64""#),
        );
        let k32 = format!(r"{KEY}\{{AB12}}");
        env.value(lm, RegView::Bits32, &k32, "DisplayName", sz("Old Game"));
        env.value(lm, RegView::Bits32, &k32, "Publisher", sz("Nexon"));
        env.value(
            lm,
            RegView::Bits32,
            &k32,
            "DisplayIcon",
            sz(r"C:\Games\Old\old.exe,0"),
        );
        env.value(
            lm,
            RegView::Bits32,
            &k32,
            "UninstallString",
            sz(r#""C:\Games\Old\unins000.exe" /SILENT"#),
        );
        // HKCU is the same key in both views: one entry.
        for view in VIEWS {
            env.value(
                Hive::CurrentUser,
                view,
                &format!(r"{KEY}\Discord"),
                "UninstallString",
                RegValue::ExpandSz(r#""%LOCALAPPDATA%\Discord\Update.exe" --uninstall"#.into()),
            );
        }
        env.vars.insert(
            "LOCALAPPDATA".into(),
            PathBuf::from(r"C:\Users\me\AppData\Local"),
        );

        let out = collect(&env);
        assert_eq!(out.state, SourceState::Ok);
        assert_eq!(out.entries.len(), 3);
        let g64 = out.entries.iter().find(|e| e.name == "Game 64").unwrap();
        assert_eq!(g64.dirs, [r"D:\Games\G64"]);
        let old = out.entries.iter().find(|e| e.name == "Old Game").unwrap();
        assert_eq!(old.publisher.as_deref(), Some("Nexon"));
        assert_eq!(old.exe_names, ["old"]);
        assert_eq!(old.dirs, [r"C:\Games\Old", r"C:\Games\Old"]);
        assert_eq!(old.tokens, ["{AB12}"]);
        let discord = out.entries.iter().find(|e| e.name == "Discord").unwrap();
        assert_eq!(discord.dirs, [r"C:\Users\me\AppData\Local\Discord"]);
    }

    #[test]
    fn apps_uninstall_missing_parts_are_partial_or_failed() {
        let lm = Hive::LocalMachine;
        // Nothing there at all: read in full, no apps.
        assert_eq!(collect(&FakeAppEnv::new()).state, SourceState::Ok);

        // One app key fails: the rest is read, the source is partial.
        let mut env = FakeAppEnv::new();
        env.value(
            lm,
            RegView::Bits64,
            &format!(r"{KEY}\A"),
            "DisplayName",
            sz("A"),
        );
        env.key(lm, RegView::Bits64, &format!(r"{KEY}\B"));
        env.fail_key(lm, RegView::Bits64, &format!(r"{KEY}\B"), "거부");
        let out = collect(&env);
        assert!(matches!(&out.state, SourceState::Partial(w) if w.contains("B: 거부")));
        assert_eq!(out.entries.len(), 1);

        // One root fails: partial. Every root fails: failed.
        let mut env = FakeAppEnv::new();
        env.fail_key(lm, RegView::Bits32, KEY, "거부");
        assert!(matches!(collect(&env).state, SourceState::Partial(_)));
        let mut env = FakeAppEnv::new();
        for hive in [Hive::LocalMachine, Hive::CurrentUser] {
            for view in VIEWS {
                env.fail_key(hive, view, KEY, "거부");
            }
        }
        assert!(matches!(collect(&env).state, SourceState::Failed(_)));
    }

    /// L8: a Steam game's key pointed at steam.exe, so the Steam data folder read as the
    /// game's ("설치됨: 데스티니 가디언즈").
    #[test]
    fn apps_uninstall_launcher_commands_stay_with_the_launcher() {
        let mut env = FakeAppEnv::new();
        let (lm, v) = (Hive::LocalMachine, RegView::Bits64);
        let game = format!(r"{KEY}\Steam App 1085660");
        env.value(lm, v, &game, "DisplayName", sz("Destiny 2"));
        env.value(
            lm,
            v,
            &game,
            "InstallLocation",
            sz(r"D:\Steam\steamapps\common\Destiny 2"),
        );
        env.value(
            lm,
            v,
            &game,
            "UninstallString",
            sz(r#""D:\Steam\steam.exe" steam://uninstall/1085660"#),
        );
        env.value(
            lm,
            v,
            &game,
            "DisplayIcon",
            sz(r"D:\Steam\steam\games\9f2d.ico"),
        );
        let steam = format!(r"{KEY}\Steam");
        env.value(lm, v, &steam, "DisplayName", sz("Steam"));
        env.value(lm, v, &steam, "DisplayIcon", sz(r"D:\Steam\steam.exe"));
        let out = collect(&env);
        let d = out.entries.iter().find(|e| e.name == "Destiny 2").unwrap();
        assert!(d.exe_names.is_empty(), "{:?}", d.exe_names);
        assert!(
            d.tokens.is_empty(),
            "the key name is Steam's: {:?}",
            d.tokens
        );
        assert!(!names::same_app("Steam", &d.name));
        let up = format!(r"{KEY}\Uplay Install 635");
        env.value(lm, v, &up, "DisplayName", sz("Some Game"));
        // The same key, empty, in the other view: no entry named "Steam App 1085660".
        env.key(lm, RegView::Bits32, &game);
        let other = format!(r"{KEY}\Steam App Helper");
        env.value(lm, v, &other, "DisplayName", sz("Helper"));
        let out2 = collect(&env);
        let tokens = |n: &str| {
            out2.entries
                .iter()
                .find(|e| e.name == n)
                .unwrap()
                .tokens
                .clone()
        };
        assert!(tokens("Some Game").is_empty());
        assert_eq!(tokens("Helper"), ["Steam App Helper"], "not a launcher id");
        assert!(out2
            .entries
            .iter()
            .all(|e| !e.name.starts_with("Steam App 1")));
        assert_eq!(d.dirs, [r"D:\Steam\steamapps\common\Destiny 2"]);
        let s = out.entries.iter().find(|e| e.name == "Steam").unwrap();
        assert_eq!(s.exe_names, ["steam"]);
        assert_eq!(s.dirs, [r"D:\Steam"]);
    }

    #[test]
    fn apps_uninstall_mui_names_and_unexpandable_paths() {
        let mut env = FakeAppEnv::new();
        let (lm, v) = (Hive::LocalMachine, RegView::Bits64);
        let k = format!(r"{KEY}\Mui");
        env.value(lm, v, &k, "DisplayName", sz("@%SystemRoot%\\x.dll,-1"));
        env.mui(lm, v, &k, "DisplayName", "넥슨 런처");
        env.value(
            lm,
            v,
            &k,
            "InstallLocation",
            RegValue::ExpandSz(r"%NOPE%\x".into()),
        );
        let out = collect(&env);
        assert_eq!(out.entries[0].name, "넥슨 런처");
        assert!(out.entries[0].dirs.is_empty());
        assert_eq!(out.dropped, 1);
    }
}
