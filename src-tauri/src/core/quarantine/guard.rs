//! The one place that decides whether the app may change the disk (M4 design 6).
//!
//! Every function in `fsops` that changes the disk takes a [`DiskWrite`], and only [`begin`]
//! makes one: the process token must not be elevated. Debug builds also refuse any target
//! outside `C:\ClearCache_TestZone` (SPEC architecture boundary); `fsops` checks the final
//! path of each handle it is about to change against [`check_testzone`].
//!
//! T1 has the token and TestZone parts. T2 adds the quarantine root, the user's SID folder and
//! its ACL (S4); T7 adds the one-app-per-user mutex.

use std::path::Path;

use crate::core::protect::CanonPath;

/// Debug builds change nothing outside this folder.
pub const TESTZONE: &str = r"C:\ClearCache_TestZone";

/// Proof that the gate passed. It cannot be built outside this module, so code that has not
/// been through [`begin`] cannot call a function that changes the disk.
#[derive(Debug)]
pub struct DiskWrite {
    _private: (),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuardError {
    /// Run as administrator: quarantine, restore and purge are refused (M4 design 6).
    Elevated,
    /// The token could not be read; refused, since elevation cannot be ruled out.
    TokenUnreadable(String),
}

impl std::fmt::Display for GuardError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            GuardError::Elevated => f.write_str(
                "관리자 권한으로 실행되어 격리·복원·완전 삭제를 막았습니다. 일반 권한으로 다시 실행하세요",
            ),
            GuardError::TokenUnreadable(e) => write!(f, "실행 권한을 확인하지 못했습니다: {e}"),
        }
    }
}

/// Checked at the start of every quarantine, restore and purge, never cached.
pub fn begin() -> Result<DiskWrite, GuardError> {
    match win::is_elevated() {
        Ok(false) => Ok(DiskWrite { _private: () }),
        Ok(true) => Err(GuardError::Elevated),
        Err(e) => Err(GuardError::TokenUnreadable(e)),
    }
}

/// The current user's SID (`S-1-5-21-…`), the name of the user's quarantine folder (S4).
pub fn user_sid() -> Result<String, String> {
    win::user_sid()
}

/// Debug builds: `path` (a final path, links resolved) must lie inside [`TESTZONE`]. Release
/// builds allow everything here; the protection checks decide there.
pub fn check_testzone(path: &Path) -> Result<(), String> {
    if !cfg!(debug_assertions) {
        return Ok(());
    }
    let zone = CanonPath::new(Path::new(TESTZONE)).ok_or("TestZone 경로를 해석하지 못함")?;
    match CanonPath::new(path) {
        Some(p) if p.starts_with(&zone) => Ok(()),
        _ => Err(format!(
            "디버그 빌드는 {TESTZONE} 밖을 바꾸지 않습니다: {}",
            path.display()
        )),
    }
}

mod win {
    use windows::core::PWSTR;
    use windows::Win32::Foundation::{CloseHandle, LocalFree, HANDLE, HLOCAL};
    use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows::Win32::Security::{
        GetTokenInformation, TokenElevation, TokenUser, TOKEN_ELEVATION, TOKEN_QUERY, TOKEN_USER,
    };
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    struct Token(HANDLE);
    impl Drop for Token {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }

    fn token() -> Result<Token, String> {
        let mut h = HANDLE::default();
        unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut h) }
            .map_err(|e| e.message())?;
        Ok(Token(h))
    }

    pub fn is_elevated() -> Result<bool, String> {
        let t = token()?;
        let mut el = TOKEN_ELEVATION::default();
        let mut len = 0u32;
        unsafe {
            GetTokenInformation(
                t.0,
                TokenElevation,
                Some(&mut el as *mut _ as *mut _),
                std::mem::size_of::<TOKEN_ELEVATION>() as u32,
                &mut len,
            )
        }
        .map_err(|e| e.message())?;
        Ok(el.TokenIsElevated != 0)
    }

    pub fn user_sid() -> Result<String, String> {
        let t = token()?;
        let mut len = 0u32;
        // The first call only reports the size.
        let _ = unsafe { GetTokenInformation(t.0, TokenUser, None, 0, &mut len) };
        if len == 0 {
            return Err("토큰 사용자 크기를 얻지 못함".into());
        }
        let mut buf = vec![0u64; (len as usize).div_ceil(8)];
        unsafe {
            GetTokenInformation(t.0, TokenUser, Some(buf.as_mut_ptr().cast()), len, &mut len)
        }
        .map_err(|e| e.message())?;
        let user = unsafe { &*(buf.as_ptr() as *const TOKEN_USER) };
        let mut s = PWSTR::null();
        unsafe { ConvertSidToStringSidW(user.User.Sid, &mut s) }.map_err(|e| e.message())?;
        let out = unsafe { s.to_string() }.map_err(|e| e.to_string());
        unsafe {
            let _ = LocalFree(Some(HLOCAL(s.0.cast())));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn t1_begin_allows_a_normal_token() {
        // Tests run unelevated; an elevated run would refuse every write.
        assert!(begin().is_ok());
    }

    #[test]
    fn t1_user_sid_looks_like_a_sid() {
        let sid = user_sid().unwrap();
        assert!(sid.starts_with("S-1-5-"), "{sid}");
    }

    #[test]
    fn t1_testzone_inside_and_outside() {
        assert!(check_testzone(Path::new(r"C:\ClearCache_TestZone\scan-tests\x")).is_ok());
        assert!(check_testzone(Path::new(r"\\?\C:\ClearCache_TestZone\a")).is_ok());
        assert!(check_testzone(Path::new(r"c:\clearcache_testzone")).is_ok());
        for p in [
            r"C:\ClearCache_TestZoneX\a",
            r"C:\Windows",
            r"D:\ClearCache_TestZone\a",
            r"C:\ClearCache_TestZone\..\Windows",
            r"\\server\share\ClearCache_TestZone",
        ] {
            assert!(check_testzone(Path::new(p)).is_err(), "{p}");
        }
    }
}
