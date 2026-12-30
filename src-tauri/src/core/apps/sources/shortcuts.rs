//! Start menu shortcuts (the user's and everyone's): each name is an app name, and each
//! target's folder is where that app runs from. At most `MAX_LINKS` links and `BUDGET` of
//! time: a link to a slow network drive must not hold the scan (조심할 점 12).

use std::path::PathBuf;
use std::time::{Duration, Instant};

use super::{exe_base, parent_dir, Misses, RawEntry, SourceOut};
use crate::core::apps::env::{expand, AppEnv, AppFolder};
use crate::core::apps::{AppSource, SourceState};

pub const MAX_LINKS: usize = 2000;
pub const BUDGET: Duration = Duration::from_secs(1);
const MAX_DEPTH: usize = 4;
const PROGRAMS: &str = r"Microsoft\Windows\Start Menu\Programs";

pub fn collect(env: &dyn AppEnv) -> SourceOut {
    collect_with(env, MAX_LINKS, BUDGET)
}

pub fn collect_with(env: &dyn AppEnv, max_links: usize, budget: Duration) -> SourceOut {
    let roots: Vec<PathBuf> = [AppFolder::RoamingAppData, AppFolder::ProgramData]
        .into_iter()
        .filter_map(|f| env.folder(f))
        .map(|p| p.join(PROGRAMS))
        .collect();
    if roots.is_empty() {
        return SourceOut::failed("시작 메뉴 폴더를 찾지 못함");
    }
    let start = Instant::now();
    let mut misses = Misses::default();
    let mut links: Vec<PathBuf> = Vec::new();
    let mut stopped = None;
    let mut stack: Vec<(PathBuf, usize)> = roots.into_iter().map(|r| (r, 0)).collect();
    while let Some((dir, depth)) = stack.pop() {
        let items = match env.list_dir(&dir) {
            Ok(Some(i)) => i,
            Ok(None) => continue,
            Err(e) => {
                misses.add(e);
                continue;
            }
        };
        for item in items {
            let path = dir.join(&item.name);
            if item.is_dir {
                if depth < MAX_DEPTH {
                    stack.push((path, depth + 1));
                }
            } else if item.name.to_lowercase().ends_with(".lnk") {
                links.push(path);
            }
        }
    }
    let mut entries = Vec::new();
    for (i, lnk) in links.iter().enumerate() {
        if i >= max_links {
            stopped = Some(format!("바로 가기 {max_links}개까지만 읽음"));
            break;
        }
        if start.elapsed() >= budget {
            stopped = Some("시간 초과로 일부만 읽음".to_string());
            break;
        }
        let Some(stem) = lnk
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .filter(|s| !s.trim().is_empty())
        else {
            continue;
        };
        let mut e = RawEntry::new(AppSource::Shortcuts, stem);
        match env.shortcut_target(lnk) {
            Ok(Some(target)) => {
                if let Some(t) = expand(env, &target.to_string_lossy()) {
                    if let Some(base) = exe_base(&t) {
                        e.exe_names.push(base);
                        if let Some(dir) = parent_dir(&t) {
                            e.dirs.push(dir);
                        }
                    }
                }
            }
            Ok(None) => {}
            Err(why) => misses.add(why),
        }
        entries.push(e);
    }
    if let Some(why) = stopped {
        misses.add(why);
    }
    let state = match misses.state() {
        SourceState::Partial(w) if entries.is_empty() && links.is_empty() => SourceState::Failed(w),
        s => s,
    };
    SourceOut {
        state,
        entries,
        dropped: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::apps::env::fake::FakeAppEnv;

    fn env() -> FakeAppEnv {
        let mut env = FakeAppEnv::new();
        env.folders.insert(
            AppFolder::RoamingAppData,
            PathBuf::from(r"C:\Users\me\AppData\Roaming"),
        );
        env.folders
            .insert(AppFolder::ProgramData, PathBuf::from(r"C:\ProgramData"));
        env.vars
            .insert("ProgramFiles".into(), PathBuf::from(r"C:\Program Files"));
        let user = format!(r"C:\Users\me\AppData\Roaming\{PROGRAMS}");
        env.shortcut(
            format!(r"{user}\Games\Some Game.lnk"),
            Ok(Some(r"D:\Games\Some\game.exe")),
        );
        env.shortcut(
            format!(r"C:\ProgramData\{PROGRAMS}\Tool.lnk"),
            Ok(Some(r"%ProgramFiles%\Tool\tool.exe")),
        );
        env.shortcut(format!(r"{user}\Advertised.lnk"), Ok(None));
        env
    }

    #[test]
    fn apps_shortcuts_give_names_and_folders() {
        let out = collect(&env());
        assert_eq!(out.state, SourceState::Ok);
        let game = out.entries.iter().find(|e| e.name == "Some Game").unwrap();
        assert_eq!(game.dirs, [r"D:\Games\Some"]);
        assert_eq!(game.exe_names, ["game"]);
        let tool = out.entries.iter().find(|e| e.name == "Tool").unwrap();
        assert_eq!(tool.dirs, [r"C:\Program Files\Tool"]);
        assert!(out.entries.iter().any(|e| e.name == "Advertised"));
    }

    /// 조심할 점 12: the link count and time caps end the source as partial.
    #[test]
    fn apps_shortcuts_stop_at_the_caps() {
        let out = collect_with(&env(), 1, BUDGET);
        assert!(matches!(&out.state, SourceState::Partial(w) if w.contains("1개까지만")));
        assert_eq!(out.entries.len(), 1);
        let out = collect_with(&env(), MAX_LINKS, Duration::ZERO);
        assert!(matches!(&out.state, SourceState::Partial(w) if w.contains("시간 초과")));
        assert!(out.entries.is_empty());
        let mut e = env();
        e.shortcut(
            format!(r"C:\ProgramData\{PROGRAMS}\Broken.lnk"),
            Err("깨진 바로 가기"),
        );
        assert!(matches!(collect(&e).state, SourceState::Partial(_)));
        assert!(matches!(
            collect(&FakeAppEnv::new()).state,
            SourceState::Failed(_)
        ));
    }
}
