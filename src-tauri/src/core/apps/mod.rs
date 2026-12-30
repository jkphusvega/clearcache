//! Leftover app data (M4b, `docs/plans/leftover-app-data.md`): for each app data folder under
//! AppData, whether an installed app owns it, with the evidence.
//!
//! This module only adds a note to folders no rule judged ("모름"), and blocks a folder that is
//! an installed app's install folder. It never raises a grade: a wrong "설치 흔적 없음" could
//! lead the user to clear data an app still uses, so every doubt ends in "판단 못함".
//!
//! - `data`: the built-in lists (`rules/apps.json`).
//! - `env`: everything read from the machine, behind `AppEnv` (tests never read the real one).
//! - `AppInventory`: what the sources found, and whether each source was read in full.

pub mod data;
pub mod env;
pub mod inventory;
pub mod link;
pub mod names;
pub mod search;
pub mod sources;
pub mod vdf;

use serde::Serialize;

use crate::core::protect::CanonPath;

/// Where an installed app was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AppSource {
    /// `Uninstall` keys: HKLM and HKCU, 64- and 32-bit views.
    Uninstall,
    /// `%LOCALAPPDATA%\Programs\*`.
    Programs,
    Steam,
    Epic,
    Gog,
    Ubisoft,
    Store,
    Shortcuts,
    PackageManagers,
    Processes,
}

impl AppSource {
    pub const ALL: [AppSource; 10] = [
        AppSource::Uninstall,
        AppSource::Programs,
        AppSource::Steam,
        AppSource::Epic,
        AppSource::Gog,
        AppSource::Ubisoft,
        AppSource::Store,
        AppSource::Shortcuts,
        AppSource::PackageManagers,
        AppSource::Processes,
    ];

    /// "설치 흔적 없음" needs every core source read in full (or found absent). The others only
    /// add "설치됨" evidence, so their failure is shown and nothing more.
    pub fn is_core(self) -> bool {
        matches!(
            self,
            AppSource::Uninstall
                | AppSource::Programs
                | AppSource::Steam
                | AppSource::Epic
                | AppSource::Gog
                | AppSource::Ubisoft
        )
    }

    /// How the summary line names it.
    pub fn label(self) -> &'static str {
        match self {
            AppSource::Uninstall => "레지스트리",
            AppSource::Programs => "사용자 앱 폴더",
            AppSource::Steam => "Steam",
            AppSource::Epic => "Epic",
            AppSource::Gog => "GOG",
            AppSource::Ubisoft => "Ubisoft Connect",
            AppSource::Store => "스토어 앱",
            AppSource::Shortcuts => "시작 메뉴",
            AppSource::PackageManagers => "패키지 관리자",
            AppSource::Processes => "실행 중인 프로그램",
        }
    }
}

/// How reading one source went. "없다" can only be said when "찾아봤다" succeeded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "kind", content = "why")]
pub enum SourceState {
    Ok,
    /// The launcher or folder is not on this machine.
    Absent,
    Failed(String),
    /// Read, but some of it could not be (a Steam library on a drive not connected).
    Partial(String),
}

impl SourceState {
    /// Read in full, or known not to be there.
    pub fn complete(&self) -> bool {
        matches!(self, SourceState::Ok | SourceState::Absent)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SourceStatus {
    pub source: AppSource,
    pub state: SourceState,
    /// Entries this source gave.
    pub entries: u32,
}

/// One installed app as one source saw it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppEntry {
    pub source: AppSource,
    pub name: String,
    pub publisher: Option<String>,
    /// Where it is installed, resolved and with bad values dropped (R2-15).
    pub install_dirs: Vec<CanonPath>,
    /// Base names of its programs (`game.exe` → `game`).
    pub exe_names: Vec<String>,
    /// Other names it goes by: key name, `installdir`, `AppName`, package name.
    pub tokens: Vec<String>,
}

/// Everything the sources found in one collection.
#[derive(Debug, Clone, Default)]
pub struct AppInventory {
    pub entries: Vec<AppEntry>,
    /// One per source that ran, in `AppSource::ALL` order.
    pub sources: Vec<SourceStatus>,
    /// Install locations dropped as unusable (a drive root, `C:\Windows`, a shared vendor
    /// folder).
    pub dropped_paths: u32,
    /// Launchers found whose games this app cannot list (Battle.net).
    pub unsupported_launchers: Vec<String>,
}

impl AppInventory {
    /// Why "설치 흔적 없음" cannot be said from this inventory: the first core source not read
    /// in full, or not run at all (the deadline passed first). `None` when every core source
    /// was read.
    pub fn core_gap(&self) -> Option<String> {
        for source in AppSource::ALL.into_iter().filter(|s| s.is_core()) {
            match self.sources.iter().find(|s| s.source == source) {
                None => return Some(format!("{}: 확인하지 못함", source.label())),
                Some(s) => match &s.state {
                    SourceState::Ok | SourceState::Absent => {}
                    SourceState::Failed(why) | SourceState::Partial(why) => {
                        return Some(format!("{}: {why}", source.label()))
                    }
                },
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(source: AppSource, state: SourceState) -> SourceStatus {
        SourceStatus {
            source,
            state,
            entries: 0,
        }
    }

    fn all(state: impl Fn(AppSource) -> SourceState) -> AppInventory {
        AppInventory {
            sources: AppSource::ALL
                .iter()
                .map(|s| status(*s, state(*s)))
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn apps_core_gap_needs_every_core_source() {
        assert_eq!(all(|_| SourceState::Ok).core_gap(), None);
        // A launcher that is not installed is fine; an auxiliary failure is not a gap.
        let inv = all(|s| match s {
            AppSource::Steam | AppSource::Gog => SourceState::Absent,
            AppSource::Store | AppSource::Shortcuts => SourceState::Failed("x".into()),
            _ => SourceState::Ok,
        });
        assert_eq!(inv.core_gap(), None);
        // Any core source not read in full stops "설치 흔적 없음".
        for core in AppSource::ALL.into_iter().filter(|s| s.is_core()) {
            let partial = all(|s| {
                if s == core {
                    SourceState::Partial("E:\\ 연결 안 됨".into())
                } else {
                    SourceState::Ok
                }
            });
            assert!(partial.core_gap().is_some_and(|g| g.contains("연결 안 됨")));
            let mut missing = all(|_| SourceState::Ok);
            missing.sources.retain(|s| s.source != core);
            assert!(missing
                .core_gap()
                .is_some_and(|g| g.contains("확인하지 못함")));
        }
        assert!(AppInventory::default().core_gap().is_some());
    }
}
