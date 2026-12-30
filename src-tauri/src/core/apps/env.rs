//! Everything the inventory reads from the machine, behind one trait: the real `Win32AppEnv`
//! and, for tests, `FakeAppEnv`. Tests never read or write the real registry or the owner's
//! launcher files (`FileOpener`·`ProtectContext::for_test` work the same way).
//!
//! Every read says three things apart: found (`Ok(Some)`), not there (`Ok(None)`), and could
//! not be read (`Err`). A source turns the last into `Failed`/`Partial`, never into "없음".

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use crate::core::paths;
use crate::core::protect::CanonPath;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Hive {
    LocalMachine,
    CurrentUser,
}

/// Which registry view (`KEY_WOW64_64KEY` / `KEY_WOW64_32KEY`). Both are read explicitly: one
/// alone misses most 32-bit games (조심할 점 5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RegView {
    Bits64,
    Bits32,
}

pub const VIEWS: [RegView; 2] = [RegView::Bits64, RegView::Bits32];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegValue {
    Sz(String),
    /// Not expanded yet: `expand` does that with the app's own folder lookup.
    ExpandSz(String),
    Dword(u32),
    Other,
}

impl RegValue {
    pub fn text(&self) -> Option<&str> {
        match self {
            RegValue::Sz(s) | RegValue::ExpandSz(s) => Some(s),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirItem {
    pub name: String,
    pub is_dir: bool,
}

/// Bases the inventory reads from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AppFolder {
    LocalAppData,
    LocalAppDataLow,
    RoamingAppData,
    ProgramData,
    Profile,
}

pub trait AppEnv: Send + Sync {
    /// Subkey names; `Ok(None)` when the key does not exist.
    fn reg_subkeys(
        &self,
        hive: Hive,
        view: RegView,
        path: &str,
    ) -> Result<Option<Vec<String>>, String>;
    /// Values of a key; `Ok(None)` when the key does not exist.
    fn reg_values(
        &self,
        hive: Hive,
        view: RegView,
        path: &str,
    ) -> Result<Option<Vec<(String, RegValue)>>, String>;
    /// `RegLoadMUIStringW` for a value such as `@%SystemRoot%\x.dll,-101`; `None` when it does
    /// not resolve.
    fn reg_mui(&self, hive: Hive, view: RegView, path: &str, name: &str) -> Option<String>;
    /// A whole file, refused (`Err`) above `max_bytes`; `Ok(None)` when it is not there.
    fn read_file(&self, path: &Path, max_bytes: u64) -> Result<Option<Vec<u8>>, String>;
    /// A folder's entries (links included as listed); `Ok(None)` when it is not there.
    fn list_dir(&self, path: &Path) -> Result<Option<Vec<DirItem>>, String>;
    fn folder(&self, f: AppFolder) -> Option<PathBuf>;
    /// A `%VAR%` the inventory may meet: shell folders from the shell, like the rules.
    fn var(&self, name: &str) -> Option<PathBuf>;
    /// Comparison form of a path read from the machine (8.3 expanded, volume GUID to drive).
    fn resolve(&self, path: &Path) -> Option<CanonPath>;
}

/// `%VAR%\rest` and `REG_EXPAND_SZ` text: every `%NAME%` through `env.var`. `None` when a
/// variable does not resolve (the value is then dropped, never guessed).
pub fn expand(env: &dyn AppEnv, s: &str) -> Option<String> {
    let mut out = String::new();
    let mut rest = s;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let end = after.find('%')?;
        let name = &after[..end];
        if name.is_empty() {
            return None;
        }
        out.push_str(&env.var(name)?.to_string_lossy());
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Some(out)
}

/// The real machine.
pub struct Win32AppEnv;

impl AppEnv for Win32AppEnv {
    fn reg_subkeys(
        &self,
        hive: Hive,
        view: RegView,
        path: &str,
    ) -> Result<Option<Vec<String>>, String> {
        let Some(k) = win::open(hive, view, path)? else {
            return Ok(None);
        };
        win::subkeys(&k).map(Some)
    }

    fn reg_values(
        &self,
        hive: Hive,
        view: RegView,
        path: &str,
    ) -> Result<Option<Vec<(String, RegValue)>>, String> {
        let Some(k) = win::open(hive, view, path)? else {
            return Ok(None);
        };
        win::values(&k).map(Some)
    }

    fn reg_mui(&self, hive: Hive, view: RegView, path: &str, name: &str) -> Option<String> {
        let k = win::open(hive, view, path).ok()??;
        win::mui(&k, name)
    }

    fn read_file(&self, path: &Path, max_bytes: u64) -> Result<Option<Vec<u8>>, String> {
        let p = paths::verbatim(path);
        let meta = match fs::metadata(&p) {
            Ok(m) => m,
            Err(e) if not_found(&e) => return Ok(None),
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        if meta.len() > max_bytes {
            return Err(format!("{}: 너무 큼({}바이트)", path.display(), meta.len()));
        }
        match fs::read(&p) {
            Ok(b) if b.len() as u64 <= max_bytes => Ok(Some(b)),
            Ok(_) => Err(format!("{}: 너무 큼", path.display())),
            Err(e) if not_found(&e) => Ok(None),
            Err(e) => Err(format!("{}: {e}", path.display())),
        }
    }

    fn list_dir(&self, path: &Path) -> Result<Option<Vec<DirItem>>, String> {
        let rd = match fs::read_dir(paths::verbatim(path)) {
            Ok(r) => r,
            Err(e) if not_found(&e) => return Ok(None),
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        let mut out = Vec::new();
        for e in rd {
            let e = e.map_err(|e| format!("{}: {e}", path.display()))?;
            let ft = e
                .file_type()
                .map_err(|e| format!("{}: {e}", path.display()))?;
            out.push(DirItem {
                name: e.file_name().to_string_lossy().into_owned(),
                is_dir: ft.is_dir(),
            });
        }
        Ok(Some(out))
    }

    fn folder(&self, f: AppFolder) -> Option<PathBuf> {
        paths::known_folder(match f {
            AppFolder::LocalAppData => paths::KnownFolder::LocalAppData,
            AppFolder::LocalAppDataLow => paths::KnownFolder::LocalAppDataLow,
            AppFolder::RoamingAppData => paths::KnownFolder::RoamingAppData,
            AppFolder::ProgramData => paths::KnownFolder::ProgramData,
            AppFolder::Profile => paths::KnownFolder::Profile,
        })
    }

    fn var(&self, name: &str) -> Option<PathBuf> {
        if name.eq_ignore_ascii_case("ProgramData") {
            return self.folder(AppFolder::ProgramData);
        }
        if name.eq_ignore_ascii_case("SystemDrive") {
            let w = paths::windows_dir()?;
            return paths::drive_letter(&w).map(|d| PathBuf::from(format!("{d}:")));
        }
        paths::lookup(name)
    }

    fn resolve(&self, path: &Path) -> Option<CanonPath> {
        CanonPath::new(&paths::resolve(path)?)
    }
}

fn not_found(e: &std::io::Error) -> bool {
    // ERROR_PATH_NOT_FOUND (3) is `NotFound` too on Windows, and a missing drive letter
    // (ERROR_INVALID_DRIVE 15, ERROR_NOT_READY 21) or network path (53, 67) is a read failure,
    // not "없음".
    e.kind() == ErrorKind::NotFound && !matches!(e.raw_os_error(), Some(15 | 21 | 53 | 67))
}

mod win {
    use super::{Hive, RegValue, RegView};
    use windows::core::{HSTRING, PCWSTR, PWSTR};
    use windows::Win32::Foundation::{
        ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_ITEMS, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS, WIN32_ERROR,
    };
    use windows::Win32::System::Registry::{
        RegCloseKey, RegEnumKeyExW, RegEnumValueW, RegLoadMUIStringW, RegOpenKeyExW,
        RegQueryInfoKeyW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY,
        KEY_WOW64_64KEY, REG_DWORD, REG_EXPAND_SZ, REG_SZ,
    };

    pub struct Key(HKEY);
    impl Drop for Key {
        fn drop(&mut self) {
            unsafe {
                let _ = RegCloseKey(self.0);
            }
        }
    }

    fn err(e: WIN32_ERROR) -> String {
        windows::core::Error::from(e.to_hresult()).message()
    }

    pub fn open(hive: Hive, view: RegView, path: &str) -> Result<Option<Key>, String> {
        let root = match hive {
            Hive::LocalMachine => HKEY_LOCAL_MACHINE,
            Hive::CurrentUser => HKEY_CURRENT_USER,
        };
        let sam = KEY_READ
            | match view {
                RegView::Bits64 => KEY_WOW64_64KEY,
                RegView::Bits32 => KEY_WOW64_32KEY,
            };
        let mut out = HKEY::default();
        let rc = unsafe { RegOpenKeyExW(root, &HSTRING::from(path), None, sam, &mut out) };
        match rc {
            ERROR_SUCCESS => Ok(Some(Key(out))),
            ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Ok(None),
            e => Err(format!("{path}: {}", err(e))),
        }
    }

    /// Longest value name (chars) and data (bytes) of a key.
    fn sizes(key: &Key) -> Result<(u32, u32, u32), String> {
        let (mut max_sub, mut max_name, mut max_data) = (0u32, 0u32, 0u32);
        let rc = unsafe {
            RegQueryInfoKeyW(
                key.0,
                None,
                None,
                None,
                None,
                Some(&mut max_sub),
                None,
                None,
                Some(&mut max_name),
                Some(&mut max_data),
                None,
                None,
            )
        };
        if rc != ERROR_SUCCESS {
            return Err(err(rc));
        }
        Ok((max_sub, max_name, max_data))
    }

    pub fn subkeys(key: &Key) -> Result<Vec<String>, String> {
        let (max_sub, _, _) = sizes(key)?;
        let mut names = Vec::new();
        for i in 0.. {
            let mut buf = vec![0u16; max_sub as usize + 1];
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

    pub fn values(key: &Key) -> Result<Vec<(String, RegValue)>, String> {
        let (_, max_name, max_data) = sizes(key)?;
        let mut out = Vec::new();
        for i in 0.. {
            let mut name = vec![0u16; max_name as usize + 1];
            let mut name_len = name.len() as u32;
            let mut data = vec![0u8; max_data as usize + 2];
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
                    let n = String::from_utf16_lossy(&name[..name_len as usize]);
                    let bytes = &data[..data_len as usize];
                    let text = || {
                        let wide: Vec<u16> = bytes
                            .as_chunks::<2>()
                            .0
                            .iter()
                            .map(|c| u16::from_le_bytes(*c))
                            .take_while(|&c| c != 0)
                            .collect();
                        String::from_utf16_lossy(&wide)
                    };
                    let v = if ty == REG_SZ.0 {
                        RegValue::Sz(text())
                    } else if ty == REG_EXPAND_SZ.0 {
                        RegValue::ExpandSz(text())
                    } else if ty == REG_DWORD.0 && bytes.len() == 4 {
                        RegValue::Dword(u32::from_le_bytes([
                            bytes[0], bytes[1], bytes[2], bytes[3],
                        ]))
                    } else {
                        RegValue::Other
                    };
                    out.push((n, v));
                }
                ERROR_NO_MORE_ITEMS => break,
                e => return Err(err(e)),
            }
        }
        Ok(out)
    }

    pub fn mui(key: &Key, name: &str) -> Option<String> {
        let mut buf = vec![0u16; 1024];
        let mut needed = 0u32;
        let rc = unsafe {
            RegLoadMUIStringW(
                key.0,
                &HSTRING::from(name),
                Some(PWSTR(buf.as_mut_ptr())),
                (buf.len() * 2) as u32,
                Some(&mut needed),
                0,
                PCWSTR::null(),
            )
        };
        if rc != ERROR_SUCCESS {
            return None;
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..end])).filter(|s| !s.is_empty())
    }
}

/// An in-memory machine for tests: registry keys, files and folders, each of which can be made
/// to fail. Keys and paths compare case-insensitively.
#[cfg(test)]
pub mod fake {
    use super::*;
    use std::collections::HashMap;

    #[derive(Debug, Clone, Default)]
    pub struct FakeKey {
        pub subkeys: Vec<String>,
        pub values: Vec<(String, RegValue)>,
    }

    #[derive(Debug, Default)]
    pub struct FakeAppEnv {
        keys: HashMap<String, FakeKey>,
        key_errors: HashMap<String, String>,
        files: HashMap<String, Vec<u8>>,
        file_errors: HashMap<String, String>,
        dirs: HashMap<String, Vec<DirItem>>,
        dir_errors: HashMap<String, String>,
        mui: HashMap<String, String>,
        pub folders: HashMap<AppFolder, PathBuf>,
        pub vars: HashMap<String, PathBuf>,
    }

    fn reg_id(hive: Hive, view: RegView, path: &str) -> String {
        format!(
            "{hive:?}|{view:?}|{}",
            path.trim_matches('\\').to_lowercase()
        )
    }

    fn path_id(p: &Path) -> String {
        p.to_string_lossy().trim_end_matches('\\').to_lowercase()
    }

    impl FakeAppEnv {
        pub fn new() -> Self {
            Self::default()
        }

        /// A key and every key above it.
        pub fn key(&mut self, hive: Hive, view: RegView, path: &str) -> &mut FakeKey {
            let parts: Vec<&str> = path.split('\\').filter(|s| !s.is_empty()).collect();
            for i in 1..parts.len() {
                let parent = parts[..i].join("\\");
                let k = self.keys.entry(reg_id(hive, view, &parent)).or_default();
                if !k.subkeys.iter().any(|s| s.eq_ignore_ascii_case(parts[i])) {
                    k.subkeys.push(parts[i].to_string());
                }
            }
            self.keys.entry(reg_id(hive, view, path)).or_default()
        }

        pub fn value(&mut self, hive: Hive, view: RegView, path: &str, name: &str, v: RegValue) {
            let k = self.key(hive, view, path);
            k.values.retain(|(n, _)| !n.eq_ignore_ascii_case(name));
            k.values.push((name.to_string(), v));
        }

        pub fn fail_key(&mut self, hive: Hive, view: RegView, path: &str, why: &str) {
            self.key_errors
                .insert(reg_id(hive, view, path), why.to_string());
        }

        pub fn mui(&mut self, hive: Hive, view: RegView, path: &str, name: &str, text: &str) {
            self.mui.insert(
                format!("{}|{}", reg_id(hive, view, path), name.to_lowercase()),
                text.to_string(),
            );
        }

        /// A folder and every folder above it.
        pub fn dir(&mut self, path: impl AsRef<Path>) {
            let path = path.as_ref();
            self.dirs.entry(path_id(path)).or_default();
            let mut child = path;
            while let Some(parent) = child.parent() {
                let Some(name) = child.file_name() else { break };
                let name = name.to_string_lossy().into_owned();
                let list = self.dirs.entry(path_id(parent)).or_default();
                if !list.iter().any(|d| d.name.eq_ignore_ascii_case(&name)) {
                    list.push(DirItem { name, is_dir: true });
                }
                child = parent;
            }
        }

        /// A file, listed in its folder.
        pub fn file(&mut self, path: impl AsRef<Path>, bytes: impl Into<Vec<u8>>) {
            let path = path.as_ref();
            if let Some(parent) = path.parent() {
                self.dir(parent);
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                let list = self.dirs.entry(path_id(parent)).or_default();
                if !list.iter().any(|d| d.name.eq_ignore_ascii_case(&name)) {
                    list.push(DirItem {
                        name,
                        is_dir: false,
                    });
                }
            }
            self.files.insert(path_id(path), bytes.into());
        }

        pub fn fail_file(&mut self, path: impl AsRef<Path>, why: &str) {
            self.file_errors
                .insert(path_id(path.as_ref()), why.to_string());
        }

        pub fn fail_dir(&mut self, path: impl AsRef<Path>, why: &str) {
            self.dir_errors
                .insert(path_id(path.as_ref()), why.to_string());
        }
    }

    impl AppEnv for FakeAppEnv {
        fn reg_subkeys(
            &self,
            hive: Hive,
            view: RegView,
            path: &str,
        ) -> Result<Option<Vec<String>>, String> {
            let id = reg_id(hive, view, path);
            if let Some(e) = self.key_errors.get(&id) {
                return Err(e.clone());
            }
            Ok(self.keys.get(&id).map(|k| k.subkeys.clone()))
        }

        fn reg_values(
            &self,
            hive: Hive,
            view: RegView,
            path: &str,
        ) -> Result<Option<Vec<(String, RegValue)>>, String> {
            let id = reg_id(hive, view, path);
            if let Some(e) = self.key_errors.get(&id) {
                return Err(e.clone());
            }
            Ok(self.keys.get(&id).map(|k| k.values.clone()))
        }

        fn reg_mui(&self, hive: Hive, view: RegView, path: &str, name: &str) -> Option<String> {
            self.mui
                .get(&format!(
                    "{}|{}",
                    reg_id(hive, view, path),
                    name.to_lowercase()
                ))
                .cloned()
        }

        fn read_file(&self, path: &Path, max_bytes: u64) -> Result<Option<Vec<u8>>, String> {
            let id = path_id(path);
            if let Some(e) = self.file_errors.get(&id) {
                return Err(e.clone());
            }
            match self.files.get(&id) {
                Some(b) if b.len() as u64 > max_bytes => Err("너무 큼".into()),
                other => Ok(other.cloned()),
            }
        }

        fn list_dir(&self, path: &Path) -> Result<Option<Vec<DirItem>>, String> {
            let id = path_id(path);
            if let Some(e) = self.dir_errors.get(&id) {
                return Err(e.clone());
            }
            Ok(self.dirs.get(&id).cloned())
        }

        fn folder(&self, f: AppFolder) -> Option<PathBuf> {
            self.folders.get(&f).cloned()
        }

        fn var(&self, name: &str) -> Option<PathBuf> {
            self.vars
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.clone())
        }

        fn resolve(&self, path: &Path) -> Option<CanonPath> {
            CanonPath::new(path)
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn apps_fake_env_tells_found_absent_and_failed_apart() {
            let mut env = FakeAppEnv::new();
            let (lm, v64) = (Hive::LocalMachine, RegView::Bits64);
            env.value(lm, v64, r"SOFTWARE\A\B", "Name", RegValue::Sz("x".into()));
            assert_eq!(
                env.reg_subkeys(lm, v64, r"software\a").unwrap(),
                Some(vec!["B".to_string()])
            );
            assert_eq!(
                env.reg_subkeys(lm, RegView::Bits32, r"SOFTWARE\A").unwrap(),
                None
            );
            env.fail_key(lm, v64, r"SOFTWARE\A\B", "거부");
            assert!(env.reg_values(lm, v64, r"SOFTWARE\A\B").is_err());

            env.file(r"C:\x\y\f.json", b"{}".to_vec());
            assert_eq!(
                env.list_dir(Path::new(r"C:\X")).unwrap(),
                Some(vec![DirItem {
                    name: "y".into(),
                    is_dir: true
                }])
            );
            assert_eq!(
                env.read_file(Path::new(r"C:\x\y\F.json"), 10)
                    .unwrap()
                    .unwrap(),
                b"{}"
            );
            assert!(env.read_file(Path::new(r"C:\x\y\f.json"), 1).is_err());
            assert_eq!(env.read_file(Path::new(r"C:\x\none"), 10).unwrap(), None);
            env.fail_dir(r"C:\x", "거부");
            assert!(env.list_dir(Path::new(r"C:\x")).is_err());
        }

        #[test]
        fn apps_expand_uses_the_env_lookup_and_refuses_unknown_names() {
            let mut env = FakeAppEnv::new();
            env.vars
                .insert("ProgramData".into(), PathBuf::from(r"C:\PD"));
            assert_eq!(
                expand(&env, r"%programdata%\Battle.net").as_deref(),
                Some(r"C:\PD\Battle.net")
            );
            assert_eq!(expand(&env, r"C:\plain").as_deref(), Some(r"C:\plain"));
            assert_eq!(expand(&env, r"%NOPE%\x"), None);
            assert_eq!(expand(&env, r"%ProgramData\x"), None);
            assert_eq!(expand(&env, r"%%\x"), None);
        }
    }
}
