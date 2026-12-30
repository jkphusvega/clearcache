//! `%LOCALAPPDATA%\Programs\*`: per-user installs (VS Code, Discord's newer builds, many
//! Electron apps). Each folder is an app; its programs give more names.

use super::{exe_base, Misses, RawEntry, SourceOut};
use crate::core::apps::env::{AppEnv, AppFolder};
use crate::core::apps::AppSource;

pub fn collect(env: &dyn AppEnv) -> SourceOut {
    let Some(local) = env.folder(AppFolder::LocalAppData) else {
        return SourceOut::failed("LocalAppData를 찾지 못함");
    };
    let root = local.join("Programs");
    let items = match env.list_dir(&root) {
        Ok(Some(i)) => i,
        Ok(None) => return SourceOut::absent(),
        Err(e) => return SourceOut::failed(e),
    };
    let mut misses = Misses::default();
    let mut entries = Vec::new();
    for item in items.into_iter().filter(|i| i.is_dir) {
        let dir = root.join(&item.name);
        let mut e = RawEntry::new(AppSource::Programs, item.name.clone());
        e.dirs.push(dir.to_string_lossy().into_owned());
        match env.list_dir(&dir) {
            Ok(Some(files)) => e.exe_names.extend(
                files
                    .iter()
                    .filter(|f| !f.is_dir)
                    .filter_map(|f| exe_base(&f.name)),
            ),
            Ok(None) => {}
            Err(why) => misses.add(why),
        }
        entries.push(e);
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
    use crate::core::apps::SourceState;
    use std::path::PathBuf;

    fn env() -> FakeAppEnv {
        let mut env = FakeAppEnv::new();
        env.folders.insert(
            AppFolder::LocalAppData,
            PathBuf::from(r"C:\Users\me\AppData\Local"),
        );
        env
    }

    #[test]
    fn apps_programs_folders_are_apps() {
        let mut env = env();
        env.file(
            r"C:\Users\me\AppData\Local\Programs\Microsoft VS Code\Code.exe",
            b"".to_vec(),
        );
        env.file(
            r"C:\Users\me\AppData\Local\Programs\x\unins000.exe",
            b"".to_vec(),
        );
        env.file(
            r"C:\Users\me\AppData\Local\Programs\loose.txt",
            b"".to_vec(),
        );
        let out = collect(&env);
        assert_eq!(out.state, SourceState::Ok);
        assert_eq!(out.entries.len(), 2);
        let code = &out
            .entries
            .iter()
            .find(|e| e.name == "Microsoft VS Code")
            .unwrap();
        assert_eq!(code.exe_names, ["Code"]);
        assert_eq!(
            code.dirs,
            [r"C:\Users\me\AppData\Local\Programs\Microsoft VS Code"]
        );
    }

    #[test]
    fn apps_programs_absent_failed_and_partial() {
        assert_eq!(collect(&env()).state, SourceState::Absent);
        assert!(matches!(
            collect(&FakeAppEnv::new()).state,
            SourceState::Failed(_)
        ));
        let mut e = env();
        e.fail_dir(r"C:\Users\me\AppData\Local\Programs", "거부");
        assert!(matches!(collect(&e).state, SourceState::Failed(_)));
        let mut e = env();
        e.dir(r"C:\Users\me\AppData\Local\Programs\A");
        e.fail_dir(r"C:\Users\me\AppData\Local\Programs\A", "거부");
        let out = collect(&e);
        assert!(matches!(out.state, SourceState::Partial(_)));
        assert_eq!(out.entries.len(), 1, "the folder name still counts");
    }
}
