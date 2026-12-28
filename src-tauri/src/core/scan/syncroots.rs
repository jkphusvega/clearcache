//! Cloud sync roots, collected once per scan. Files inside a sync root are never opened by
//! accounting; M4 blocks quarantine there (S7).
//!
//! Three kinds of evidence (M4 T0, 2nd audit B2):
//! - Registered roots: SyncRootManager (every Cloud Files API provider), OneDrive accounts and
//!   the OneDrive environment variables.
//! - Settings files of tools that do not register: Dropbox `info.json`, Syncthing
//!   `config.xml`.
//! - Marker entries a tool keeps in each root it syncs (`MARKERS`). The walk and `check_item`
//!   look for them, since several tools keep their folder list where it cannot be read
//!   (Synology Drive and Google Drive in SQLite, MEGA base64-encoded).
//!
//! Each source reports how many roots it found or why it failed (D14). A missing key is "found
//! 0", not a failure; failures are access/read errors and roots that cannot be put in comparison
//! form. Detection fails closed: a source that cannot vouch for an empty answer (environment
//! variables are simply unset when OneDrive is absent) does not count as a success.

use serde::Serialize;
use std::path::{Path, PathBuf};

use crate::core::paths;
use crate::core::protect::CanonPath;

pub trait SyncRootSource: Send + Sync {
    fn name(&self) -> &'static str;
    fn read(&self) -> Result<Vec<PathBuf>, String>;
    /// "Found 0" from this source means there are none. False for sources whose silence
    /// proves nothing; they count as a success only when they find something.
    fn authoritative(&self) -> bool {
        true
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct SourceResult {
    pub source: &'static str,
    pub found: usize,
    pub error: Option<String>,
    /// Counted as a working source for `all_failed`.
    pub succeeded: bool,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct SyncRootDetection {
    pub sources: Vec<SourceResult>,
    pub roots: Vec<String>,
    /// At least one source failed → UI warning "동기화 폴더 감지 일부 실패".
    pub partial_failure: bool,
    /// No source succeeded → accounting inside the user folder is skipped ("미검증") and
    /// selection there is refused (D11).
    pub all_failed: bool,
    /// The same roots in comparison form, for `contains`.
    #[serde(skip)]
    root_canon: Vec<CanonPath>,
}

impl SyncRootDetection {
    pub fn detect(sources: &[Box<dyn SyncRootSource>]) -> Self {
        let mut det = SyncRootDetection::default();
        for s in sources {
            let (found, error) = match s.read() {
                Ok(found) => (found.len(), det.add_found(found)),
                Err(e) => (0, Some(e)),
            };
            det.sources.push(SourceResult {
                source: s.name(),
                found,
                succeeded: error.is_none() && (s.authoritative() || found > 0),
                error,
            });
        }
        det.partial_failure = det.sources.iter().any(|s| s.error.is_some());
        det.all_failed = !det.sources.iter().any(|s| s.succeeded);
        det.refresh_roots();
        det
    }

    /// Roots the walk found by their marker entries (`MARKERS`), added after the walk so that
    /// accounting, selection and the scan's summary treat them like any other root. They never
    /// clear `all_failed`: finding one marked root says nothing about roots without markers.
    pub fn add_marker_roots(&mut self, roots: &[PathBuf]) {
        if roots.is_empty() {
            return;
        }
        let error = self.add_found(roots.to_vec());
        self.partial_failure |= error.is_some();
        self.sources.push(SourceResult {
            source: "markers",
            found: roots.len(),
            succeeded: error.is_none(),
            error,
        });
        self.refresh_roots();
    }

    fn refresh_roots(&mut self) {
        self.roots = self
            .root_canon
            .iter()
            .map(|c| c.to_path_buf().to_string_lossy().into_owned())
            .collect();
    }

    /// Adds one source's roots; the error names the ones that could not be used.
    fn add_found(&mut self, found: Vec<PathBuf>) -> Option<String> {
        // Keep every root in the form the walk compares against. One that only
        // Windows can resolve (`C:\od\.\root`, `\\?\Volume{…}\od`) is resolved first;
        // one that cannot be resolved fails its source instead of disappearing.
        // Stored in comparison form (8.3 aliases expanded), so `contains` and the
        // protection check agree (2nd audit C1). A root registered through a link
        // also protects where the link leads, since the walk only sees the target
        // (2nd audit A4).
        let mut bad = Vec::new();
        for p in found {
            let canon =
                CanonPath::new(&p).or_else(|| paths::resolve(&p).and_then(|r| CanonPath::new(&r)));
            let Some(canon) = canon else {
                bad.push(p.to_string_lossy().into_owned());
                continue;
            };
            // A root that does not exist has nothing to protect behind it; one that
            // exists but cannot be followed fails its source (focused review 3).
            let target = match paths::final_path(&canon.to_path_buf()) {
                Ok(t) => t.and_then(|t| CanonPath::new(&t)),
                Err(e) => {
                    bad.push(format!("{} (링크 대상 확인 실패: {e})", p.display()));
                    None
                }
            };
            for r in std::iter::once(canon).chain(target) {
                if !self.root_canon.contains(&r) {
                    self.root_canon.push(r);
                }
            }
        }
        (!bad.is_empty()).then(|| format!("경로를 확인할 수 없음: {}", bad.join(", ")))
    }

    /// `path` is a root or inside one, compared the way `ProtectContext` compares (8.3
    /// expanded, trailing dots and spaces dropped, NTFS case rules), so the scan's marking and
    /// accounting agree with the protection check (focused review 4). A path that cannot be
    /// put in that form counts as inside.
    pub fn contains(&self, path: &Path) -> bool {
        match CanonPath::new(path) {
            Some(c) => self.root_canon.iter().any(|r| c.starts_with(r)),
            None => !self.root_canon.is_empty(),
        }
    }

    /// For tests and the CLI: a detection with fixed roots and no failures.
    pub fn with_roots(roots: Vec<PathBuf>) -> Self {
        struct Fixed(Vec<PathBuf>);
        impl SyncRootSource for Fixed {
            fn name(&self) -> &'static str {
                "fixed"
            }
            fn read(&self) -> Result<Vec<PathBuf>, String> {
                Ok(self.0.clone())
            }
        }
        Self::detect(&[Box::new(Fixed(roots))])
    }
}

pub fn system_sources() -> Vec<Box<dyn SyncRootSource>> {
    vec![
        Box::new(win::SyncRootManager),
        Box::new(win::OneDriveAccounts),
        Box::new(EnvVars),
        Box::new(Dropbox {
            dirs: ["APPDATA", "LOCALAPPDATA"]
                .iter()
                .map(|v| paths::env_path(v).map(|d| d.join("Dropbox")))
                .collect(),
        }),
        Box::new(Syncthing {
            dir: paths::env_path("LOCALAPPDATA").map(|d| d.join("Syncthing")),
            home: paths::env_path("USERPROFILE"),
        }),
    ]
}

pub fn detect_system() -> SyncRootDetection {
    SyncRootDetection::detect(&system_sources())
}

/// Entries a sync tool keeps in the top of each folder it syncs. A folder holding one is a sync
/// root even when no settings file names it (M4 T0). Matched by name, file or folder alike.
/// - Dropbox: `.dropbox` (file) and `.dropbox.cache` (folder).
/// - Syncthing: `.stfolder` (the default `markerName`).
/// - Synology Drive Client: `.SynologyWorkingDirectory`.
/// - MEGA desktop app: `.debris` (the sync's local rubbish).
/// - Google Drive for desktop (mirrored folders): `.tmp.drivedownload`, `.tmp.driveupload`.
///
/// A false match only blocks a folder from selection, so the list errs toward more names.
pub const MARKERS: &[&str] = &[
    ".dropbox",
    ".dropbox.cache",
    ".stfolder",
    ".SynologyWorkingDirectory",
    ".debris",
    ".tmp.drivedownload",
    ".tmp.driveupload",
];

pub fn is_marker(name: &str) -> bool {
    MARKERS.iter().any(|m| paths::eq_ci(name, m))
}

/// Whether `dir` holds a marker. An error other than "not found" is returned, so callers can
/// fail closed.
pub fn has_marker(dir: &Path) -> std::io::Result<bool> {
    for m in MARKERS {
        match std::fs::symlink_metadata(paths::verbatim(&dir.join(m))) {
            Ok(_) => return Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Ok(false)
}

/// The nearest folder above `path` (not `path` itself) that holds a marker. On an error the
/// folder that could not be checked is returned with it.
pub fn marked_ancestor(path: &Path) -> Result<Option<PathBuf>, (PathBuf, std::io::Error)> {
    for anc in path.ancestors().skip(1) {
        if anc.as_os_str().is_empty() {
            continue;
        }
        match has_marker(anc) {
            Ok(true) => return Ok(Some(anc.to_path_buf())),
            Ok(false) => {}
            Err(e) => return Err((anc.to_path_buf(), e)),
        }
    }
    Ok(None)
}

/// Reads a settings file; a missing one is `None` (the tool is not installed or never ran).
fn read_settings(path: &Path) -> Result<Option<String>, String> {
    match std::fs::read(path) {
        Ok(bytes) => String::from_utf8(bytes)
            .map(Some)
            .map_err(|_| format!("{}: UTF-8이 아님", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// Dropbox `info.json` in `%APPDATA%\Dropbox` or `%LOCALAPPDATA%\Dropbox`: one object per
/// linked account (`personal`, `business`), each with the folder in `path`.
struct Dropbox {
    /// `None` where the environment variable is unset.
    dirs: Vec<Option<PathBuf>>,
}

impl SyncRootSource for Dropbox {
    fn name(&self) -> &'static str {
        "dropbox"
    }
    fn read(&self) -> Result<Vec<PathBuf>, String> {
        let mut found = Vec::new();
        for dir in &self.dirs {
            let Some(dir) = dir else {
                return Err("APPDATA 또는 LOCALAPPDATA 환경 변수가 없음".into());
            };
            let file = dir.join("info.json");
            if let Some(text) = read_settings(&file)? {
                found.extend(
                    parse_dropbox_info(&text).map_err(|e| format!("{}: {e}", file.display()))?,
                );
            }
        }
        Ok(found)
    }
}

/// Every account's `path`. An account without one is an error, not a skip.
pub fn parse_dropbox_info(text: &str) -> Result<Vec<PathBuf>, String> {
    let v: serde_json::Value = serde_json::from_str(text).map_err(|e| format!("JSON 오류: {e}"))?;
    let accounts = v.as_object().ok_or("최상위가 객체가 아님")?;
    accounts
        .iter()
        .map(|(name, acct)| {
            acct.get("path")
                .and_then(|p| p.as_str())
                .filter(|p| !p.is_empty())
                .map(PathBuf::from)
                .ok_or_else(|| format!("계정 {name}에 path가 없음"))
        })
        .collect()
}

/// Syncthing `config.xml` in `%LOCALAPPDATA%\Syncthing`: one `<folder path="…">` per synced
/// folder. `~` at the start stands for the user folder.
struct Syncthing {
    dir: Option<PathBuf>,
    home: Option<PathBuf>,
}

impl SyncRootSource for Syncthing {
    fn name(&self) -> &'static str {
        "syncthing"
    }
    fn read(&self) -> Result<Vec<PathBuf>, String> {
        let Some(dir) = &self.dir else {
            return Err("LOCALAPPDATA 환경 변수가 없음".into());
        };
        let file = dir.join("config.xml");
        let Some(text) = read_settings(&file)? else {
            return Ok(vec![]);
        };
        let raw = parse_syncthing_folders(&text).map_err(|e| format!("{}: {e}", file.display()))?;
        raw.into_iter()
            .map(|p| match p.strip_prefix('~') {
                Some(rest) if rest.is_empty() || rest.starts_with(['\\', '/']) => {
                    let home = self.home.as_ref().ok_or("USERPROFILE 환경 변수가 없음")?;
                    Ok(home.join(rest.trim_start_matches(['\\', '/'])))
                }
                _ => Ok(PathBuf::from(p)),
            })
            .collect()
    }
}

/// The `path` of every `<folder>` element outside `<defaults>` (the template for new folders,
/// whose `path` is not a synced folder). A `<folder>` without a `path` is an error.
pub fn parse_syncthing_folders(text: &str) -> Result<Vec<String>, String> {
    let mut body = text.to_string();
    while let Some(start) = body.find("<defaults") {
        let end = body[start..]
            .find("</defaults>")
            .map(|e| start + e + "</defaults>".len())
            .or_else(|| body[start..].find("/>").map(|e| start + e + 2))
            .ok_or("<defaults>가 닫히지 않음")?;
        body.replace_range(start..end, "");
    }
    if !body.contains("<configuration") {
        return Err("<configuration>이 없음".into());
    }
    let mut out = Vec::new();
    let mut rest = body.as_str();
    while let Some(i) = rest.find("<folder") {
        rest = &rest[i + "<folder".len()..];
        // `<folders>` or another longer name is a different element.
        if !rest.starts_with(|c: char| c.is_whitespace() || c == '>' || c == '/') {
            continue;
        }
        let tag = &rest[..rest.find('>').ok_or("<folder>가 닫히지 않음")?];
        let path = xml_attr(tag, "path").ok_or("<folder>에 path가 없음")?;
        if path.is_empty() {
            return Err("<folder>의 path가 비어 있음".into());
        }
        out.push(path);
    }
    Ok(out)
}

/// One attribute of an XML start tag, with the five named and numeric entities decoded.
fn xml_attr(tag: &str, name: &str) -> Option<String> {
    let mut rest = tag;
    loop {
        let i = rest.find(name)?;
        let before = rest[..i].chars().last();
        rest = &rest[i + name.len()..];
        if !before.is_some_and(char::is_whitespace) {
            continue;
        }
        let after = rest.trim_start();
        let Some(after) = after.strip_prefix('=') else {
            continue;
        };
        let after = after.trim_start();
        let quote = after.chars().next().filter(|q| *q == '"' || *q == '\'')?;
        let value = &after[1..];
        let end = value.find(quote)?;
        return decode_entities(&value[..end]);
    }
}

fn decode_entities(s: &str) -> Option<String> {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let end = rest[i..].find(';')? + i;
        let ent = &rest[i + 1..end];
        let ch = match ent {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            _ => {
                let n = if let Some(h) = ent.strip_prefix("#x").or_else(|| ent.strip_prefix("#X")) {
                    u32::from_str_radix(h, 16).ok()?
                } else {
                    ent.strip_prefix('#')?.parse().ok()?
                };
                char::from_u32(n)?
            }
        };
        out.push(ch);
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    Some(out)
}

struct EnvVars;

impl SyncRootSource for EnvVars {
    fn name(&self) -> &'static str {
        "env"
    }
    fn authoritative(&self) -> bool {
        false
    }
    fn read(&self) -> Result<Vec<PathBuf>, String> {
        Ok(["OneDrive", "OneDriveConsumer", "OneDriveCommercial"]
            .iter()
            .filter_map(|v| paths::env_path(v))
            .collect())
    }
}

mod win {
    use super::SyncRootSource;
    use std::path::PathBuf;
    use windows::core::{HSTRING, PWSTR};
    use windows::Win32::Foundation::{
        ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS, WIN32_ERROR,
    };
    use windows::Win32::System::Registry::{
        RegCloseKey, RegEnumKeyExW, RegEnumValueW, RegGetValueW, RegOpenKeyExW, HKEY,
        HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, REG_EXPAND_SZ, REG_SZ, RRF_RT_REG_SZ,
    };

    struct Key(HKEY);
    impl Drop for Key {
        fn drop(&mut self) {
            unsafe {
                let _ = RegCloseKey(self.0);
            }
        }
    }

    /// `Ok(None)` if the key does not exist.
    fn open(parent: HKEY, sub: &str) -> Result<Option<Key>, String> {
        let mut out = HKEY::default();
        let rc = unsafe { RegOpenKeyExW(parent, &HSTRING::from(sub), None, KEY_READ, &mut out) };
        match rc {
            ERROR_SUCCESS => Ok(Some(Key(out))),
            ERROR_FILE_NOT_FOUND => Ok(None),
            e => Err(format!("{sub}: {}", err(e))),
        }
    }

    fn err(e: WIN32_ERROR) -> String {
        windows::core::Error::from(e.to_hresult()).message()
    }

    fn subkeys(key: &Key) -> Result<Vec<String>, String> {
        let mut names = Vec::new();
        for i in 0.. {
            let mut buf = [0u16; 512];
            let mut len = buf.len() as u32;
            let rc = unsafe {
                RegEnumKeyExW(
                    key.0,
                    i,
                    Some(PWSTR(buf.as_mut_ptr())),
                    &mut len,
                    None,
                    None,
                    None,
                    None,
                )
            };
            match rc {
                ERROR_SUCCESS => names.push(String::from_utf16_lossy(&buf[..len as usize])),
                ERROR_NO_MORE_ITEMS => break,
                e => return Err(err(e)),
            }
        }
        Ok(names)
    }

    /// String values (REG_SZ / REG_EXPAND_SZ) of a key.
    fn string_values(key: &Key) -> Result<Vec<String>, String> {
        let mut out = Vec::new();
        for i in 0.. {
            let mut name = [0u16; 512];
            let mut name_len = name.len() as u32;
            let mut data = vec![0u8; 4096];
            let mut data_len = data.len() as u32;
            let mut ty = 0u32;
            let rc = unsafe {
                RegEnumValueW(
                    key.0,
                    i,
                    Some(PWSTR(name.as_mut_ptr())),
                    &mut name_len,
                    None,
                    Some(&mut ty),
                    Some(data.as_mut_ptr()),
                    Some(&mut data_len),
                )
            };
            match rc {
                ERROR_SUCCESS => {
                    if ty == REG_SZ.0 || ty == REG_EXPAND_SZ.0 {
                        let wide: Vec<u16> = data[..data_len as usize]
                            .as_chunks::<2>()
                            .0
                            .iter()
                            .map(|c| u16::from_le_bytes(*c))
                            .take_while(|&c| c != 0)
                            .collect();
                        let v = String::from_utf16_lossy(&wide);
                        out.push(if ty == REG_EXPAND_SZ.0 {
                            expand(&v)?
                        } else {
                            v
                        });
                    }
                }
                ERROR_NO_MORE_ITEMS => break,
                e => return Err(err(e)),
            }
        }
        Ok(out)
    }

    /// `%USERPROFILE%\OneDrive` → the real path. A value that does not expand is an error.
    fn expand(s: &str) -> Result<String, String> {
        use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
        let src = HSTRING::from(s);
        let mut buf = vec![0u16; 1024];
        loop {
            let n = unsafe { ExpandEnvironmentStringsW(&src, Some(&mut buf)) } as usize;
            if n == 0 {
                return Err(format!("환경 변수를 펼치지 못함: {s}"));
            }
            if n <= buf.len() {
                let out = String::from_utf16_lossy(&buf[..n - 1]);
                return if out.contains('%') {
                    Err(format!("환경 변수를 펼치지 못함: {s}"))
                } else {
                    Ok(out)
                };
            }
            buf.resize(n, 0);
        }
    }

    /// `HKLM\...\SyncRootManager\<provider>\UserSyncRoots`: value name = SID, data = path.
    pub struct SyncRootManager;
    impl SyncRootSource for SyncRootManager {
        fn name(&self) -> &'static str {
            "sync_root_manager"
        }
        fn read(&self) -> Result<Vec<PathBuf>, String> {
            let base = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\SyncRootManager";
            let Some(root) = open(HKEY_LOCAL_MACHINE, base)? else {
                return Ok(vec![]);
            };
            let mut found = Vec::new();
            for provider in subkeys(&root)? {
                if let Some(k) = open(root.0, &format!(r"{provider}\UserSyncRoots"))? {
                    // Every value is a root; one that is not a usable path fails this source
                    // in `detect` rather than being skipped here.
                    found.extend(string_values(&k)?.into_iter().map(PathBuf::from));
                }
            }
            Ok(found)
        }
    }

    /// `HKCU\Software\Microsoft\OneDrive\Accounts\*\UserFolder`.
    pub struct OneDriveAccounts;
    impl SyncRootSource for OneDriveAccounts {
        fn name(&self) -> &'static str {
            "onedrive_accounts"
        }
        fn read(&self) -> Result<Vec<PathBuf>, String> {
            let Some(accounts) = open(HKEY_CURRENT_USER, r"Software\Microsoft\OneDrive\Accounts")?
            else {
                return Ok(vec![]);
            };
            let mut found = Vec::new();
            for acct in subkeys(&accounts)? {
                let mut buf = [0u16; 1024];
                let mut len = (buf.len() * 2) as u32;
                let rc = unsafe {
                    RegGetValueW(
                        accounts.0,
                        &HSTRING::from(acct.as_str()),
                        &HSTRING::from("UserFolder"),
                        RRF_RT_REG_SZ,
                        None,
                        Some(buf.as_mut_ptr().cast()),
                        Some(&mut len),
                    )
                };
                match rc {
                    ERROR_SUCCESS => {
                        let s = String::from_utf16_lossy(&buf[..(len as usize / 2)]);
                        let s = s.trim_end_matches('\0');
                        found.push(PathBuf::from(s));
                    }
                    ERROR_FILE_NOT_FOUND => {}
                    e => return Err(format!("{acct}: {}", err(e))),
                }
            }
            Ok(found)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake(&'static str, Result<Vec<PathBuf>, String>);
    impl SyncRootSource for Fake {
        fn name(&self) -> &'static str {
            self.0
        }
        fn read(&self) -> Result<Vec<PathBuf>, String> {
            self.1.clone()
        }
    }

    #[test]
    fn syncroots_merge_and_contains() {
        let det = SyncRootDetection::detect(&[
            Box::new(Fake("a", Ok(vec![PathBuf::from(r"C:\Users\me\OneDrive")]))),
            Box::new(Fake("b", Ok(vec![PathBuf::from(r"c:\users\me\onedrive\")]))),
        ]);
        assert_eq!(det.roots.len(), 1);
        assert!(!det.partial_failure && !det.all_failed);
        assert!(det.contains(Path::new(r"C:\Users\me\OneDrive\Docs\a.txt")));
        assert!(!det.contains(Path::new(r"C:\Users\me\OneDriveX")));
    }

    #[test]
    fn syncroots_one_failure_sets_warning() {
        let det = SyncRootDetection::detect(&[
            Box::new(Fake("a", Err("access denied".into()))),
            Box::new(Fake("b", Ok(vec![PathBuf::from(r"C:\OD")]))),
        ]);
        assert!(det.partial_failure);
        assert!(!det.all_failed);
        assert_eq!(det.sources[0].error.as_deref(), Some("access denied"));
        assert_eq!(det.sources[1].found, 1);
    }

    #[test]
    fn syncroots_all_failed() {
        let det = SyncRootDetection::detect(&[
            Box::new(Fake("a", Err("x".into()))),
            Box::new(Fake("b", Err("y".into()))),
        ]);
        assert!(det.partial_failure && det.all_failed);
    }

    // ----- M4 T0: tools that do not register -----

    use crate::core::testzone::{fixture, write_file};

    #[test]
    fn t0_dropbox_info_lists_every_account() {
        let text = r#"{"personal": {"path": "C:\\Users\\me\\Dropbox", "host": 1, "is_team": false},
                       "business": {"path": "D:\\Dropbox (Work)", "host": 2}}"#;
        let mut got = parse_dropbox_info(text).unwrap();
        got.sort();
        assert_eq!(
            got,
            [
                PathBuf::from(r"C:\Users\me\Dropbox"),
                PathBuf::from(r"D:\Dropbox (Work)")
            ]
        );
        assert!(parse_dropbox_info(r#"{"personal": {"host": 1}}"#).is_err());
        assert!(parse_dropbox_info(r#"{"personal": {"path": ""}}"#).is_err());
        assert!(parse_dropbox_info("not json").is_err());
        assert!(parse_dropbox_info("[]").is_err());
        assert_eq!(parse_dropbox_info("{}").unwrap(), Vec::<PathBuf>::new());
    }

    #[test]
    fn t0_dropbox_source_reads_both_folders_and_skips_missing() {
        let fx = fixture();
        let roaming = fx.path().join("Roaming");
        let local = fx.path().join("Local");
        std::fs::create_dir_all(&local).unwrap();
        std::fs::create_dir_all(&roaming).unwrap();
        let src = Dropbox {
            dirs: vec![Some(roaming.clone()), Some(local.clone())],
        };
        assert_eq!(src.read().unwrap(), Vec::<PathBuf>::new(), "not installed");
        std::fs::write(
            local.join("info.json"),
            r#"{"personal": {"path": "C:\\DB"}}"#,
        )
        .unwrap();
        assert_eq!(src.read().unwrap(), [PathBuf::from(r"C:\DB")]);
        std::fs::write(roaming.join("info.json"), "{broken").unwrap();
        assert!(src.read().unwrap_err().contains("info.json"));
        assert!(Dropbox { dirs: vec![None] }.read().is_err());
    }

    const SYNCTHING: &str = r#"<configuration version="37">
    <folder id="a" label="Docs &amp; more" path="C:\Sync &amp; Docs" type="sendreceive">
        <device id="X"></device>
    </folder>
    <folder id='b' path='~\Sync'/>
    <folder id="c" label="path=&quot;fake&quot;" path="D:\&#xC2DC;&#45;x"></folder>
    <device id="X" name="pc"></device>
    <defaults>
        <folder id="" label="" path="~" type="sendreceive"></folder>
    </defaults>
</configuration>"#;

    #[test]
    fn t0_syncthing_folders_skip_defaults_and_decode() {
        assert_eq!(
            parse_syncthing_folders(SYNCTHING).unwrap(),
            [r"C:\Sync & Docs", r"~\Sync", "D:\\시-x"]
        );
        assert!(parse_syncthing_folders(
            r#"<configuration><folder id="a"></folder></configuration>"#
        )
        .is_err());
        assert!(
            parse_syncthing_folders(r#"<configuration><folder path=""/></configuration>"#).is_err()
        );
        assert!(parse_syncthing_folders("<html></html>").is_err());
        assert!(parse_syncthing_folders("<configuration><defaults>").is_err());
        assert_eq!(
            parse_syncthing_folders("<configuration><folders/></configuration>").unwrap(),
            Vec::<String>::new()
        );
    }

    #[test]
    fn t0_syncthing_source_expands_home() {
        let fx = fixture();
        let dir = fx.path().join("Syncthing");
        let src = Syncthing {
            dir: Some(dir.clone()),
            home: Some(PathBuf::from(r"C:\Users\me")),
        };
        assert_eq!(src.read().unwrap(), Vec::<PathBuf>::new(), "not installed");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("config.xml"), SYNCTHING).unwrap();
        assert_eq!(
            src.read().unwrap(),
            [
                PathBuf::from(r"C:\Sync & Docs"),
                PathBuf::from(r"C:\Users\me\Sync"),
                PathBuf::from("D:\\시-x"),
            ]
        );
        let no_home = Syncthing {
            dir: Some(dir),
            home: None,
        };
        assert!(no_home.read().is_err());
    }

    #[test]
    fn t0_markers_found_above_and_case_insensitive() {
        let fx = fixture();
        let sync = fx.path().join("MEGA");
        std::fs::create_dir_all(sync.join(".DEBRIS")).unwrap();
        let deep = sync.join("a").join("b");
        std::fs::create_dir_all(&deep).unwrap();
        assert!(has_marker(&sync).unwrap());
        assert!(!has_marker(&deep).unwrap());
        assert_eq!(marked_ancestor(&deep).unwrap(), Some(sync.clone()));
        assert_eq!(
            marked_ancestor(&sync).unwrap(),
            None,
            "the path itself is not above"
        );
        let gd = fx.path().join("My Drive");
        write_file(&gd.join(".tmp.drivedownload").join("x"), 1);
        assert_eq!(marked_ancestor(&gd.join("f.txt")).unwrap(), Some(gd));
        for m in MARKERS {
            assert!(is_marker(&m.to_uppercase()), "{m}");
        }
        assert!(!is_marker(".stfolderx") && !is_marker("dropbox"));
    }

    #[test]
    fn t0_marker_roots_join_but_never_clear_all_failed() {
        let mut det = SyncRootDetection::detect(&[Box::new(Fake("a", Err("x".into())))]);
        assert!(det.all_failed);
        det.add_marker_roots(&[PathBuf::from(r"C:\Sync")]);
        assert!(det.all_failed);
        assert!(det.contains(Path::new(r"C:\Sync\x")));
        assert_eq!(det.roots, [r"C:\Sync"]);
        let m = det.sources.last().unwrap();
        assert_eq!((m.source, m.found, m.succeeded), ("markers", 1, true));
        let before = det.sources.len();
        det.add_marker_roots(&[]);
        assert_eq!(
            det.sources.len(),
            before,
            "nothing found adds no source line"
        );
    }

    #[test]
    fn syncroots_system_sources_run() {
        // Read-only probe of the real registry/env; must not error on a normal machine.
        let det = detect_system();
        assert_eq!(det.sources.len(), 5);
        for s in &det.sources {
            eprintln!("{}: found {} error {:?}", s.source, s.found, s.error);
        }
    }
}
