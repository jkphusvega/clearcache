//! Collects the inventory: every source in turn until the deadline, then every install
//! location resolved and filtered in one place (R2-15 extended, 조심할 점 4).

use std::path::Path;
use std::time::Instant;

use super::data::AppsData;
use super::env::{AppEnv, AppFolder};
use super::sources::{self, RawEntry, SourceOut};
use super::{AppEntry, AppInventory, AppSource, SourceState, SourceStatus};
use crate::core::protect::CanonPath;

pub const TIMED_OUT: &str = "시간 초과";

/// Install locations that would tie an app to everything below them: a drive root, a folder
/// at or above the user's AppData, a program files root, or anything in Windows.
pub struct PathFilter {
    /// Dropped when the location is one of these or above one.
    above: Vec<CanonPath>,
    /// Dropped when the location is exactly one of these.
    exact: Vec<CanonPath>,
    /// Dropped when the location is inside one of these.
    inside: Vec<CanonPath>,
}

impl PathFilter {
    pub fn new(env: &dyn AppEnv) -> Self {
        let folder = |f| env.folder(f).and_then(|p| env.resolve(&p));
        let var = |n: &str| env.var(n).and_then(|p| env.resolve(&p));
        Self {
            above: [
                AppFolder::LocalAppData,
                AppFolder::LocalAppDataLow,
                AppFolder::RoamingAppData,
                AppFolder::Profile,
            ]
            .into_iter()
            .filter_map(folder)
            .collect(),
            exact: ["ProgramFiles", "ProgramFiles(x86)"]
                .into_iter()
                .filter_map(var)
                .chain(folder(AppFolder::ProgramData))
                .collect(),
            inside: var("SystemRoot").into_iter().collect(),
        }
    }

    pub fn keep(&self, c: &CanonPath) -> bool {
        !c.comps.is_empty()
            && !self.above.iter().any(|b| b.starts_with(c))
            && !self.exact.iter().any(|e| e == c)
            && !self.inside.iter().any(|w| c.starts_with(w))
    }
}

/// One source's turn: `None` when the deadline passed before it started.
type Source = fn(&dyn AppEnv) -> SourceOut;

pub const CORE: [(AppSource, Source); 6] = [
    (AppSource::Uninstall, sources::uninstall::collect),
    (AppSource::Programs, sources::programs::collect),
    (AppSource::Steam, sources::steam::collect),
    (AppSource::Epic, sources::games::epic),
    (AppSource::Gog, sources::games::gog),
    (AppSource::Ubisoft, sources::games::ubisoft),
];

/// Evidence for "설치됨" only: their failure is shown and stops nothing.
pub const AUXILIARY: [(AppSource, Source); 4] = [
    (AppSource::Store, sources::extra::store),
    (AppSource::Shortcuts, sources::shortcuts::collect),
    (AppSource::PackageManagers, sources::extra::package_managers),
    (AppSource::Processes, sources::extra::processes),
];

/// Runs every source until `deadline`; a source not started by then is `Failed(시간 초과)`.
/// A source that started keeps running to its end (registry and file reads cannot be
/// interrupted); the caller stops waiting at the deadline instead (eng review A1).
pub fn collect(env: &dyn AppEnv, data: &AppsData, deadline: Instant) -> AppInventory {
    let mut raw: Vec<RawEntry> = Vec::new();
    let mut inv = AppInventory::default();
    for (source, run) in CORE.into_iter().chain(AUXILIARY) {
        let out = if Instant::now() >= deadline {
            SourceOut::failed(TIMED_OUT)
        } else {
            run(env)
        };
        inv.sources.push(SourceStatus {
            source,
            state: out.state,
            entries: out.entries.len() as u32,
        });
        inv.dropped_paths += out.dropped;
        raw.extend(out.entries);
    }
    if Instant::now() < deadline {
        inv.unsupported_launchers = sources::extra::unsupported_launchers(env, data);
    }
    resolve_all(env, raw, &mut inv);
    inv
}

/// The inventory when the wait ran out before it was ready (eng review A1): every source
/// failed, so nothing can be "설치 흔적 없음".
pub fn timed_out() -> AppInventory {
    AppInventory {
        sources: CORE
            .into_iter()
            .chain(AUXILIARY)
            .map(|(source, _)| SourceStatus {
                source,
                state: SourceState::Failed(TIMED_OUT.into()),
                entries: 0,
            })
            .collect(),
        ..AppInventory::default()
    }
}

/// Resolves every install location, drops the unusable ones and the shared vendor folders.
fn resolve_all(env: &dyn AppEnv, raw: Vec<RawEntry>, inv: &mut AppInventory) {
    let filter = PathFilter::new(env);
    let mut entries: Vec<AppEntry> = raw
        .into_iter()
        .map(|r| {
            let mut dirs: Vec<CanonPath> = Vec::new();
            for d in &r.dirs {
                let d = d.trim().trim_matches('"');
                let p = Path::new(d);
                let resolved = if p.is_absolute() {
                    env.resolve(p)
                } else {
                    None
                };
                match resolved {
                    Some(c) if filter.keep(&c) => {
                        if !dirs.contains(&c) {
                            dirs.push(c);
                        }
                    }
                    // Only the core sources' bad values are worth showing: a running
                    // program in `C:\Windows` or a shortcut to one is not a bad value.
                    _ if r.source.is_core() => inv.dropped_paths += 1,
                    _ => {}
                }
            }
            AppEntry {
                source: r.source,
                name: r.name,
                publisher: r.publisher,
                install_dirs: dirs,
                exe_names: r.exe_names,
                tokens: r.tokens,
            }
        })
        .collect();
    // A folder holding two or more other apps' install folders is a vendor's shared parent
    // (`C:\Program Files\Vendor`): as an install location it would block all of them.
    let all: Vec<(usize, CanonPath)> = entries
        .iter()
        .enumerate()
        .flat_map(|(i, e)| e.install_dirs.iter().map(move |d| (i, d.clone())))
        .collect();
    for (i, e) in entries.iter_mut().enumerate() {
        let before = e.install_dirs.len();
        e.install_dirs.retain(|d| {
            let mut owners: Vec<usize> = all
                .iter()
                .filter(|(j, x)| *j != i && x.comps.len() == d.comps.len() + 1 && x.starts_with(d))
                .map(|(j, _)| *j)
                .collect();
            owners.dedup();
            owners.len() < 2
        });
        if e.source.is_core() {
            inv.dropped_paths += (before - e.install_dirs.len()) as u32;
        }
    }
    inv.entries = entries;
}

/// Whether the inventory said anything about this source (for tests and the summary).
pub fn state_of(inv: &AppInventory, source: AppSource) -> Option<&SourceState> {
    inv.sources
        .iter()
        .find(|s| s.source == source)
        .map(|s| &s.state)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::apps::data;
    use crate::core::apps::env::fake::FakeAppEnv;
    use crate::core::apps::env::{Hive, RegValue, RegView};
    use crate::core::apps::sources::uninstall::KEY;
    use std::path::PathBuf;
    use std::time::Duration;

    fn machine() -> FakeAppEnv {
        let mut env = FakeAppEnv::new();
        for (f, p) in [
            (AppFolder::LocalAppData, r"C:\Users\me\AppData\Local"),
            (AppFolder::LocalAppDataLow, r"C:\Users\me\AppData\LocalLow"),
            (AppFolder::RoamingAppData, r"C:\Users\me\AppData\Roaming"),
            (AppFolder::Profile, r"C:\Users\me"),
            (AppFolder::ProgramData, r"C:\ProgramData"),
        ] {
            env.folders.insert(f, PathBuf::from(p));
        }
        for (n, p) in [
            ("ProgramFiles", r"C:\Program Files"),
            ("ProgramFiles(x86)", r"C:\Program Files (x86)"),
            ("SystemRoot", r"C:\Windows"),
        ] {
            env.vars.insert(n.into(), PathBuf::from(p));
        }
        env
    }

    fn app(env: &mut FakeAppEnv, key: &str, location: &str) {
        env.value(
            Hive::LocalMachine,
            RegView::Bits64,
            &format!(r"{KEY}\{key}"),
            "InstallLocation",
            RegValue::Sz(location.into()),
        );
    }

    fn dirs_of(inv: &AppInventory, key: &str) -> Vec<String> {
        inv.entries
            .iter()
            .find(|e| e.name == key)
            .unwrap()
            .install_dirs
            .iter()
            .map(|c| c.to_path_buf().to_string_lossy().into_owned())
            .collect()
    }

    fn run(env: &FakeAppEnv) -> AppInventory {
        let d = data::builtin().data.unwrap();
        collect(env, &d, Instant::now() + Duration::from_secs(60))
    }

    /// 조심할 점 4 / R2-15: values that would tie an app to everything are dropped.
    #[test]
    fn apps_bad_install_locations_are_dropped() {
        let mut env = machine();
        let bad = [
            ("Root", r"C:\"),
            ("DRoot", r"D:\"),
            ("Users", r"C:\Users"),
            ("Profile", r"C:\Users\me"),
            ("AppData", r"C:\Users\me\AppData"),
            ("Local", r"C:\Users\me\AppData\Local\"),
            ("Roaming", r"c:\users\me\appdata\roaming"),
            ("PF", r"C:\Program Files"),
            ("PF86", r"C:\Program Files (x86)"),
            ("PD", r"C:\ProgramData"),
            ("Installer", r"C:\Windows\Installer\{ABC}"),
            ("Relative", r"Games\X"),
            ("Dots", r"C:\Games\..\X"),
        ];
        for (k, loc) in bad {
            app(&mut env, k, loc);
        }
        app(&mut env, "Good", r"C:\Users\me\AppData\Local\Discord");
        app(&mut env, "PFApp", r"C:\Program Files\App");
        let inv = run(&env);
        for (k, _) in bad {
            assert!(dirs_of(&inv, k).is_empty(), "{k} must be dropped");
        }
        assert_eq!(
            dirs_of(&inv, "Good"),
            [r"C:\Users\me\AppData\Local\Discord"]
        );
        assert_eq!(dirs_of(&inv, "PFApp"), [r"C:\Program Files\App"]);
        assert_eq!(inv.dropped_paths, bad.len() as u32);
    }

    #[test]
    fn apps_shared_vendor_folders_are_dropped() {
        let mut env = machine();
        app(&mut env, "Suite", r"D:\Vendor");
        app(&mut env, "A", r"D:\Vendor\A");
        app(&mut env, "B", r"D:\Vendor\B");
        app(&mut env, "Lone", r"D:\Solo");
        app(&mut env, "LoneChild", r"D:\Solo\Child");
        let inv = run(&env);
        assert!(dirs_of(&inv, "Suite").is_empty());
        assert_eq!(dirs_of(&inv, "A"), [r"D:\Vendor\A"]);
        // One app below is not a shared parent.
        assert_eq!(dirs_of(&inv, "Lone"), [r"D:\Solo"]);
        assert_eq!(inv.dropped_paths, 1);
    }

    #[test]
    fn apps_sources_after_the_deadline_time_out() {
        let env = machine();
        let d = data::builtin().data.unwrap();
        let inv = collect(&env, &d, Instant::now());
        assert_eq!(inv.sources.len(), CORE.len() + AUXILIARY.len());
        for s in &inv.sources {
            assert_eq!(s.state, SourceState::Failed(TIMED_OUT.into()));
        }
        assert!(inv.core_gap().is_some_and(|g| g.contains(TIMED_OUT)));
        let inv = run(&env);
        assert_eq!(state_of(&inv, AppSource::Uninstall), Some(&SourceState::Ok));
        assert_eq!(state_of(&inv, AppSource::Steam), Some(&SourceState::Absent));
        assert_eq!(inv.core_gap(), None);
    }

    /// Reads this machine (read-only) once, to see the Win32 code work. Prints counts only.
    #[test]
    #[ignore]
    fn apps_live_inventory_counts() {
        let d = data::builtin().data.unwrap();
        let start = Instant::now();
        let inv = collect(
            &crate::core::apps::env::Win32AppEnv,
            &d,
            start + Duration::from_secs(5),
        );
        println!(
            "took {:?}, unsupported launchers {}",
            start.elapsed(),
            inv.unsupported_launchers.len()
        );
        for s in &inv.sources {
            println!("{:?}: {:?} ({} entries)", s.source, s.state, s.entries);
        }
        println!(
            "entries {}, with install dirs {}, dropped paths {}",
            inv.entries.len(),
            inv.entries
                .iter()
                .filter(|e| !e.install_dirs.is_empty())
                .count(),
            inv.dropped_paths
        );
    }
}
