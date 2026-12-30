//! The note for one candidate folder, and the check right before quarantine.
//!
//! Order (plan "이름 맞추기"): an install location here → 설치 폴더 (blocked); a running program
//! from here → 설치됨; a name that cannot be judged → 판단 못함; a matching name → 설치됨; the
//! vendor alone matching → 판단 못함; otherwise "설치 흔적 없음" only when every core source was
//! read, nothing below failed to read, nothing changed for `idle_days`, and no program is inside.
//! Every doubt ends in 판단 못함.

use serde::Serialize;

use super::data::AppsData;
use super::names;
use super::{AppEntry, AppInventory, AppSource, SourceState};
use crate::core::protect::CanonPath;

/// FILETIME ticks per day.
pub const DAY: u64 = 24 * 3600 * 10_000_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "state")]
pub enum AppLink {
    /// An installed app's name matched, or its program runs from here.
    Installed {
        name: String,
        via: AppSource,
        running: bool,
    },
    /// An installed app's install location is here, inside, or around this folder.
    InstallDir { name: String, via: AppSource },
    /// In no list checked, unchanged for a while, no program inside. Never "unused".
    NoTrace {
        /// Days since anything below was written or created; `None` when nothing is below.
        unchanged_days: Option<u32>,
        /// The sources that were read and listed apps.
        sources: Vec<AppSource>,
        /// Launchers found whose games were not checked.
        unsupported_launchers: Vec<String>,
        save_files: u32,
        save_example: Option<String>,
    },
    /// Could not tell, and why.
    Unknown { why: String },
}

impl AppLink {
    pub fn is_install_dir(&self) -> bool {
        matches!(self, AppLink::InstallDir { .. })
    }
}

/// A vendor folder's line: its products are noted one by one, the vendor only counts them.
/// Choosing the vendor takes them all, so the screen asks every time and warns about the saves
/// of its "설치 흔적 없음" products (M4b audit P-2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct VendorSummary {
    /// Products with a note.
    pub units: u32,
    /// Of those, "설치 흔적 없음".
    pub no_trace: u32,
    /// Of those, "설치됨" (an install folder blocks the vendor instead).
    pub installed: u32,
    /// Save-like files in its "설치 흔적 없음" products.
    pub save_files: u32,
}

/// What the scan knows about one candidate folder.
#[derive(Debug, Clone)]
pub struct Candidate<'a> {
    pub path: &'a CanonPath,
    /// The folder's own name.
    pub name: &'a str,
    /// The vendor folder above, when this folder is a vendor's product.
    pub vendor: Option<&'a str>,
    /// FILETIME of the latest write or creation of anything below; 0 when nothing is below.
    pub latest: u64,
    /// Something below could not be read (its times are unknown).
    pub unreadable: bool,
    /// `.exe`, `.dll`, `.sys`, `.msi` files below.
    pub exe_files: u32,
    pub save_files: u32,
    pub save_example: Option<&'a str>,
    /// A link, in a sync root, or protected: never annotated (조심할 점 15).
    pub excluded: bool,
}

pub struct Rules<'a> {
    pub data: &'a AppsData,
    pub idle_days: u32,
    /// FILETIME of the scan.
    pub now: u64,
}

fn related(a: &CanonPath, b: &CanonPath) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

/// Every name an entry goes by.
fn entry_names(e: &AppEntry) -> Vec<String> {
    let mut v = vec![e.name.clone()];
    v.extend(e.publisher.clone());
    v.extend(e.tokens.iter().cloned());
    v.extend(e.exe_names.iter().cloned());
    for d in &e.install_dirs {
        v.extend(d.comps.iter().rev().take(2).cloned());
    }
    v
}

fn matches_any(names: &[&str], e: &AppEntry) -> bool {
    let theirs = entry_names(e);
    names
        .iter()
        .any(|n| theirs.iter().any(|t| names::same_app(n, t)))
}

fn installed_at(path: &CanonPath) -> impl Fn(&&AppEntry) -> bool + '_ {
    move |e| e.install_dirs.iter().any(|d| related(d, path))
}

/// An installed app (not a running program) whose install location is here, inside or around.
pub fn install_dir_at<'a>(path: &CanonPath, inv: &'a AppInventory) -> Option<&'a AppEntry> {
    inv.entries
        .iter()
        .filter(|e| e.source != AppSource::Processes)
        .find(installed_at(path))
}

/// Step 1: an install location here, inside or around (조심할 점 3), or a program running from
/// one of those.
fn path_link(path: &CanonPath, inv: &AppInventory) -> Option<AppLink> {
    if let Some(e) = install_dir_at(path, inv) {
        return Some(AppLink::InstallDir {
            name: e.name.clone(),
            via: e.source,
        });
    }
    if let Some(e) = inv
        .entries
        .iter()
        .filter(|e| e.source == AppSource::Processes)
        .find(installed_at(path))
    {
        return Some(AppLink::Installed {
            name: e.name.clone(),
            via: e.source,
            running: true,
        });
    }
    None
}

/// Step 3: an installed app by this name or an alias of it, leaning to "설치됨" (조심할 점 7).
fn name_link(name: &str, inv: &AppInventory, data: &AppsData) -> Option<AppLink> {
    let own = names::with_aliases(name, data);
    inv.entries
        .iter()
        .find(|e| matches_any(&own, e))
        .map(|e| AppLink::Installed {
            name: e.name.clone(),
            via: e.source,
            running: false,
        })
}

/// Whether an app is installed at or by this folder now, for the check right before
/// quarantine (L7): the path and name steps of `annotate` alone.
pub fn installed_now(
    path: &CanonPath,
    name: &str,
    inv: &AppInventory,
    data: &AppsData,
) -> Option<AppLink> {
    path_link(path, inv).or_else(|| {
        names::unusable(name, data)
            .is_none()
            .then(|| name_link(name, inv, data))
            .flatten()
    })
}

pub fn annotate(c: &Candidate, inv: &AppInventory, rules: &Rules) -> Option<AppLink> {
    if c.excluded {
        return None;
    }
    // 1. Path.
    if let Some(l) = path_link(c.path, inv) {
        return Some(l);
    }
    // 2. A name that says nothing.
    if let Some(why) = names::unusable(c.name, rules.data) {
        return Some(AppLink::Unknown { why: why.into() });
    }
    // 3. Names.
    if let Some(l) = name_link(c.name, inv, rules.data) {
        return Some(l);
    }
    if let Some(vendor) = c.vendor {
        let theirs = names::with_aliases(vendor, rules.data);
        if let Some(e) = inv.entries.iter().find(|e| matches_any(&theirs, e)) {
            return Some(AppLink::Unknown {
                why: format!("같은 회사의 다른 앱이 설치됨({})", e.name),
            });
        }
    }
    // 4. Nothing matched: "설치 흔적 없음" only past every check.
    if let Some(gap) = inv.core_gap() {
        return Some(AppLink::Unknown {
            why: format!("설치 목록 일부를 읽지 못함({gap})"),
        });
    }
    if c.unreadable {
        return Some(AppLink::Unknown {
            why: "안의 일부를 읽지 못함".into(),
        });
    }
    if c.latest > rules.now {
        return Some(AppLink::Unknown {
            why: "수정 시각이 미래로 되어 있음".into(),
        });
    }
    let idle = u64::from(rules.idle_days) * DAY;
    if c.latest > 0 && rules.now - c.latest < idle {
        return Some(AppLink::Unknown {
            why: format!("최근 {}일 안에 바뀜", rules.idle_days),
        });
    }
    if c.exe_files > 0 {
        return Some(AppLink::Unknown {
            why: "실행 파일이 들어 있음".into(),
        });
    }
    Some(AppLink::NoTrace {
        unchanged_days: (c.latest > 0).then(|| ((rules.now - c.latest) / DAY) as u32),
        sources: inv
            .sources
            .iter()
            .filter(|s| s.state == SourceState::Ok)
            .map(|s| s.source)
            .collect(),
        unsupported_launchers: inv.unsupported_launchers.clone(),
        save_files: c.save_files,
        save_example: c.save_example.map(str::to_string),
    })
}

/// Right before quarantine (plan "격리 직전 재검사"): `picked` is the note the row had when the
/// user chose it, `now` the note from a fresh inventory, `core_gap_now` whether that inventory
/// could say "설치 흔적 없음" at all.
pub fn recheck(picked: &AppLink, now: Option<&AppLink>, core_gap_now: bool) -> Result<(), String> {
    match now {
        Some(AppLink::InstallDir { name, .. }) => {
            return Err(format!("스캔 뒤 설치된 앱의 설치 폴더로 확인됨: {name}"))
        }
        Some(AppLink::Installed { name, .. }) if !matches!(picked, AppLink::Installed { .. }) => {
            return Err(format!("스캔 뒤 설치됨: {name}"))
        }
        _ => {}
    }
    if matches!(picked, AppLink::NoTrace { .. }) && core_gap_now {
        return Err("설치 목록을 다시 확인하지 못함".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::apps::data;
    use crate::core::apps::SourceStatus;
    use std::path::Path;

    const NOW: u64 = 133_800_000_000_000_000;

    fn canon(p: &str) -> CanonPath {
        CanonPath::new(Path::new(p)).unwrap()
    }

    fn entry(source: AppSource, name: &str, dirs: &[&str]) -> AppEntry {
        AppEntry {
            source,
            name: name.into(),
            publisher: None,
            install_dirs: dirs.iter().map(|d| canon(d)).collect(),
            exe_names: vec![],
            tokens: vec![],
        }
    }

    fn inventory(entries: Vec<AppEntry>) -> AppInventory {
        AppInventory {
            entries,
            sources: AppSource::ALL
                .iter()
                .map(|s| SourceStatus {
                    source: *s,
                    state: SourceState::Ok,
                    entries: 0,
                })
                .collect(),
            dropped_paths: 0,
            unsupported_launchers: vec![],
        }
    }

    /// A folder that passes every check: unchanged 200 days, no program, readable.
    fn quiet<'a>(path: &'a CanonPath, name: &'a str) -> Candidate<'a> {
        Candidate {
            path,
            name,
            vendor: None,
            latest: NOW - 200 * DAY,
            unreadable: false,
            exe_files: 0,
            save_files: 0,
            save_example: None,
            excluded: false,
        }
    }

    fn run(c: &Candidate, inv: &AppInventory) -> AppLink {
        let d = data::builtin().data.unwrap();
        annotate(
            c,
            inv,
            &Rules {
                data: &d,
                idle_days: 90,
                now: NOW,
            },
        )
        .unwrap()
    }

    fn unknown(l: &AppLink, part: &str) -> bool {
        matches!(l, AppLink::Unknown { why } if why.contains(part))
    }

    const LOCAL: &str = r"C:\Users\me\AppData\Local";

    #[test]
    fn apps_link_paths_names_and_vendors() {
        let p = canon(&format!(r"{LOCAL}\Discord"));
        // Install location here, inside, or around → 설치 폴더.
        for dir in [
            format!(r"{LOCAL}\Discord"),
            format!(r"{LOCAL}\Discord\app-1.0"),
        ] {
            let inv = inventory(vec![entry(AppSource::Uninstall, "Discord", &[&dir])]);
            assert!(run(&quiet(&p, "Discord"), &inv).is_install_dir());
        }
        let inside = canon(&format!(r"{LOCAL}\Vendor\Game"));
        let inv = inventory(vec![entry(
            AppSource::Shortcuts,
            "Vendor suite",
            &[&format!(r"{LOCAL}\Vendor")],
        )]);
        assert!(run(&quiet(&inside, "Game"), &inv).is_install_dir());

        // A program running from here.
        let inv = inventory(vec![entry(
            AppSource::Processes,
            "tool",
            &[&format!(r"{LOCAL}\Discord")],
        )]);
        assert!(matches!(
            run(&quiet(&p, "Discord"), &inv),
            AppLink::Installed { running: true, .. }
        ));

        // Names, aliases, publishers.
        let mut nexon = entry(AppSource::Uninstall, "넥슨 런처", &[]);
        nexon.publisher = Some("넥슨코리아".into());
        let n = canon(&format!(r"{LOCAL}\Nexon"));
        assert!(matches!(
            run(&quiet(&n, "Nexon"), &inventory(vec![nexon])),
            AppLink::Installed { running: false, .. }
        ));
        let code = entry(AppSource::Programs, "Microsoft VS Code", &[]);
        let c = canon(&format!(r"{LOCAL}\Code"));
        assert!(matches!(
            run(&quiet(&c, "Code"), &inventory(vec![code])),
            AppLink::Installed { .. }
        ));

        // The vendor alone (LocalLow <회사>\<다른 제품>).
        let mut other = entry(AppSource::Steam, "Other Product", &[]);
        other.publisher = Some("Some Studio".into());
        let g = canon(r"C:\Users\me\AppData\LocalLow\Some Studio\Old Game");
        let mut cand = quiet(&g, "Old Game");
        cand.vendor = Some("Some Studio");
        assert!(unknown(
            &run(&cand, &inventory(vec![other])),
            "같은 회사의 다른 앱"
        ));

        // Names that say nothing.
        for name in ["{3F2504E0-4F89-11D3-9A0C-0305E82C3301}", "Cache", "ab"] {
            let q = canon(&format!(r"{LOCAL}\{name}"));
            assert!(unknown(
                &run(&quiet(&q, name), &inventory(vec![])),
                "판단할 수 없음"
            ));
        }
    }

    /// Each extra check alone keeps "설치 흔적 없음" away (L4 mutation targets).
    #[test]
    fn apps_link_no_trace_needs_every_check() {
        let p = canon(&format!(r"{LOCAL}\Old Game"));
        let base = quiet(&p, "Old Game");
        let empty = inventory(vec![]);
        assert!(matches!(
            run(&base, &empty),
            AppLink::NoTrace {
                unchanged_days: Some(200),
                ..
            }
        ));

        let mut gap = inventory(vec![]);
        gap.sources[2].state = SourceState::Partial("라이브러리 E:\\ 연결 안 됨".into());
        assert!(unknown(&run(&base, &gap), "설치 목록 일부"));

        let recent = Candidate {
            latest: NOW - 10 * DAY,
            ..base.clone()
        };
        assert!(unknown(&run(&recent, &empty), "최근 90일"));
        let future = Candidate {
            latest: NOW + DAY,
            ..base.clone()
        };
        assert!(unknown(&run(&future, &empty), "미래"));
        let exe = Candidate {
            exe_files: 1,
            ..base.clone()
        };
        assert!(unknown(&run(&exe, &empty), "실행 파일"));
        let unreadable = Candidate {
            unreadable: true,
            ..base.clone()
        };
        assert!(unknown(&run(&unreadable, &empty), "읽지 못함"));
        let excluded = Candidate {
            excluded: true,
            ..base.clone()
        };
        let d = data::builtin().data.unwrap();
        let rules = Rules {
            data: &d,
            idle_days: 90,
            now: NOW,
        };
        assert_eq!(annotate(&excluded, &empty, &rules), None);

        // An auxiliary failure does not stop it; launchers and saves ride along.
        let mut aux = inventory(vec![]);
        aux.sources[7].state = SourceState::Failed("x".into());
        aux.unsupported_launchers = vec!["Battle.net".into()];
        let saves = Candidate {
            save_files: 3,
            save_example: Some(r"Saved\SaveGames\slot1.sav"),
            ..base.clone()
        };
        match run(&saves, &aux) {
            AppLink::NoTrace {
                unsupported_launchers,
                save_files,
                sources,
                ..
            } => {
                assert_eq!(unsupported_launchers, ["Battle.net"]);
                assert_eq!(save_files, 3);
                assert!(!sources.contains(&AppSource::Shortcuts));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn apps_recheck_refuses_only_changes_that_matter() {
        let no_trace = AppLink::NoTrace {
            unchanged_days: Some(100),
            sources: vec![],
            unsupported_launchers: vec![],
            save_files: 0,
            save_example: None,
        };
        let unknown = AppLink::Unknown { why: "x".into() };
        let installed = AppLink::Installed {
            name: "G".into(),
            via: AppSource::Steam,
            running: false,
        };
        let dir = AppLink::InstallDir {
            name: "G".into(),
            via: AppSource::Steam,
        };
        // Installed since the scan.
        assert!(recheck(&no_trace, Some(&installed), false).is_err());
        assert!(recheck(&unknown, Some(&installed), false).is_err());
        // Picked knowing it was installed (a big cache of an installed app): allowed.
        assert!(recheck(&installed, Some(&installed), false).is_ok());
        // An install folder now: refused whatever it was.
        for picked in [&no_trace, &unknown, &installed] {
            assert!(recheck(picked, Some(&dir), false).is_err());
        }
        // The fresh inventory could not be read: only a "설치 흔적 없음" pick is refused.
        assert!(recheck(&no_trace, Some(&no_trace), true).is_err());
        assert!(recheck(&unknown, Some(&unknown), true).is_ok());
        assert!(recheck(&installed, Some(&installed), true).is_ok());
        assert!(recheck(&no_trace, Some(&no_trace), false).is_ok());
    }
}
