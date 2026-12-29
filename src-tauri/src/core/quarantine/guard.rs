//! The one place that decides whether the app may change the disk (M4 design 6).
//!
//! Every function in `fsops` that changes the disk takes a [`DiskWrite`], and only [`begin`]
//! makes one: the process token must not be elevated. Debug builds also refuse any target
//! outside `C:\ClearCache_TestZone` (SPEC architecture boundary); `fsops` checks the final
//! path of each handle it is about to change against [`check_testzone`].
//!
//! It also opens the user's quarantine folder `<root>\<SID>` and checks its owner and DACL (S4,
//! T2), and holds the one-app-per-user mutex (T7).

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use super::fsops::{self, Chain, FsError, Handle, SecurityDescriptor};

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
    /// The quarantine folder is not as it must be (a link, another owner, outside the TestZone
    /// in a debug build, or it cannot be made); every operation is refused.
    Folder(String),
}

impl std::fmt::Display for GuardError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            GuardError::Elevated => f.write_str(
                "관리자 권한으로 실행되어 격리·복원·완전 삭제를 막았습니다. 일반 권한으로 다시 실행하세요",
            ),
            GuardError::TokenUnreadable(e) => write!(f, "실행 권한을 확인하지 못했습니다: {e}"),
            GuardError::Folder(e) => write!(f, "격리함 폴더를 확인할 수 없습니다: {e}"),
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

// ----- the user's quarantine folder (S4) -----

/// The protected DACL of the user's quarantine folder: the user and SYSTEM, inheritance cut
/// (M4 design 1). Day and item folders inherit it.
pub fn user_folder_sddl(sid: &str) -> String {
    format!("D:P(A;OICI;FA;;;{sid})(A;OICI;FA;;;SY)")
}

/// What the security of an existing user folder calls for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderVerdict {
    Ok,
    /// Owned by the user but the DACL differs: put the protected DACL back.
    RepairDacl,
    /// Not the user's: every operation is refused.
    Refuse(String),
}

/// Judges `sddl` (`O:<owner>D:<dacl>`, as `fsops::security_sddl` reads it) against the folder
/// of `sid`. The DACL must be protected (`P`; `AI`/`AR` may come with it) and hold exactly the
/// two entries of [`user_folder_sddl`], in any order.
pub fn judge_user_folder(sddl: &str, sid: &str) -> FolderVerdict {
    let Some((owner, dacl)) = sddl
        .strip_prefix("O:")
        .and_then(|rest| rest.split_once("D:"))
    else {
        return FolderVerdict::Refuse(format!("보안 정보를 읽지 못함: {sddl}"));
    };
    if owner != sid {
        return FolderVerdict::Refuse(format!("소유자가 현재 사용자가 아님: {owner}"));
    }
    let (flags, aces) = dacl.split_at(dacl.find('(').unwrap_or(dacl.len()));
    let mut got: Vec<&str> = aces
        .trim_start_matches('(')
        .trim_end_matches(')')
        .split(")(")
        .collect();
    got.sort_unstable();
    let user_ace = format!("A;OICI;FA;;;{sid}");
    let mut want = vec![user_ace.as_str(), "A;OICI;FA;;;SY"];
    want.sort_unstable();
    if flags.contains('P') && got == want {
        FolderVerdict::Ok
    } else {
        FolderVerdict::RepairDacl
    }
}

/// The current user's quarantine folder `<root>\<SID>`, checked and held open: every folder
/// from the volume root down is held without delete sharing and none is a link.
#[derive(Debug)]
pub struct UserFolder {
    _above: Chain,
    _root: Handle,
    dir: Handle,
    path: PathBuf,
}

impl UserFolder {
    /// The `<SID>` folder, opened to list.
    pub fn dir(&self) -> &Handle {
        &self.dir
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The day folder `name` (`YYYY-MM-DD`), opened to list and held; created if missing,
    /// inheriting the user folder's DACL.
    pub fn day_dir(&self, w: &DiskWrite, name: &str) -> Result<Handle, GuardError> {
        if !is_day(name) {
            return Err(GuardError::Folder(format!("날짜 폴더 이름이 아님: {name}")));
        }
        hold_or_create(w, &self.dir, OsStr::new(name), None)
    }
}

/// `YYYY-MM-DD` in ASCII digits.
pub fn is_day(name: &str) -> bool {
    let b = name.as_bytes();
    b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b.iter()
            .enumerate()
            .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
}

/// Opens `name` inside `parent` held, creating it (with `sd`, or inheriting) when missing.
fn hold_or_create(
    w: &DiskWrite,
    parent: &Handle,
    name: &OsStr,
    sd: Option<&SecurityDescriptor>,
) -> Result<Handle, GuardError> {
    let folder = |e: FsError| GuardError::Folder(format!("{}: {e}", name.to_string_lossy()));
    match fsops::hold_dir_in(parent, name) {
        Err(FsError::NotFound) => {}
        r => return r.map_err(folder),
    }
    match fsops::create_dir_in(w, parent, name, sd) {
        // Created, or made meanwhile by someone else: either way, open it as any other.
        Ok(created) => drop(created),
        Err(FsError::NameCollision) => {}
        Err(e) => return Err(folder(e)),
    }
    fsops::hold_dir_in(parent, name).map_err(folder)
}

/// Opens (creating what is missing) and checks the current user's folder under `root` (S4).
/// The root keeps inherited security so other users can make their own folders; the user's
/// folder gets [`user_folder_sddl`]. A link anywhere, or a user folder owned by someone else,
/// refuses everything; a changed DACL on the user's own folder is put back.
pub fn open_user_folder(w: &DiskWrite, root: &Path) -> Result<UserFolder, GuardError> {
    check_testzone(root).map_err(GuardError::Folder)?;
    let sid = user_sid().map_err(GuardError::TokenUnreadable)?;
    let (Some(parent), Some(root_name)) = (root.parent(), root.file_name()) else {
        return Err(GuardError::Folder(format!(
            "격리함 위치가 아님: {}",
            root.display()
        )));
    };
    let above = fsops::hold_chain(parent).map_err(|e| GuardError::Folder(e.to_string()))?;
    let root_dir = hold_or_create(w, above.dir(), root_name, None)?;
    let sd = SecurityDescriptor::from_sddl(&user_folder_sddl(&sid))
        .map_err(|e| GuardError::Folder(e.to_string()))?;
    let sid_name = OsStr::new(&sid);
    let mut dir = hold_or_create(w, &root_dir, sid_name, Some(&sd))?;
    let read = |h: &Handle| fsops::security_sddl(h).map_err(|e| GuardError::Folder(e.to_string()));
    match judge_user_folder(&read(&dir)?, &sid) {
        FolderVerdict::Ok => {}
        FolderVerdict::Refuse(why) => return Err(GuardError::Folder(why)),
        FolderVerdict::RepairDacl => {
            drop(dir);
            fsops::set_protected_dacl(w, &root_dir, sid_name, &sd)
                .map_err(|e| GuardError::Folder(format!("권한을 다시 걸지 못함: {e}")))?;
            dir = hold_or_create(w, &root_dir, sid_name, Some(&sd))?;
            let again = read(&dir)?;
            if judge_user_folder(&again, &sid) != FolderVerdict::Ok {
                return Err(GuardError::Folder(format!("권한이 그대로임: {again}")));
            }
        }
    }
    Ok(UserFolder {
        _above: above,
        _root: root_dir,
        dir,
        path: root.join(&sid),
    })
}

// ----- one app per user (M4 design 6) -----

/// `Local\ClearCache-<SID>` (`-debug` in debug builds, which use their own records and
/// TestZone folder): two copies of the app never change the same records and folder at once.
pub fn app_mutex_name() -> String {
    let sid = user_sid().unwrap_or_default();
    let build = if cfg!(debug_assertions) { "-debug" } else { "" };
    format!(r"Local\ClearCache-{sid}{build}")
}

/// Held for as long as the app runs.
#[derive(Debug)]
pub struct OneApp {
    _held: win::Mutex,
}

/// Takes the named mutex `name`; `None` when another holder exists (another copy runs).
pub fn one_app(name: &str) -> Result<Option<OneApp>, String> {
    Ok(win::mutex(name)?.map(|m| OneApp { _held: m }))
}

/// The message box shown before a second copy ends.
pub fn tell_already_running() {
    win::message_box("ClearCache", "ClearCache가 이미 실행 중입니다");
}

mod win {
    use windows::core::{HSTRING, PCWSTR, PWSTR};
    use windows::Win32::Foundation::{
        CloseHandle, GetLastError, LocalFree, ERROR_ALREADY_EXISTS, HANDLE, HLOCAL,
    };
    use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows::Win32::Security::{
        GetTokenInformation, TokenElevation, TokenUser, TOKEN_ELEVATION, TOKEN_QUERY, TOKEN_USER,
    };
    use windows::Win32::System::Threading::CreateMutexW;
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONINFORMATION, MB_OK};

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

    #[derive(Debug)]
    pub struct Mutex(HANDLE);
    impl Drop for Mutex {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
    // The handle is only closed, from whichever thread drops it.
    unsafe impl Send for Mutex {}
    unsafe impl Sync for Mutex {}

    pub fn mutex(name: &str) -> Result<Option<Mutex>, String> {
        let wide = HSTRING::from(name);
        let h =
            unsafe { CreateMutexW(None, false, PCWSTR(wide.as_ptr())) }.map_err(|e| e.message())?;
        let existed = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        let m = Mutex(h);
        Ok((!existed).then_some(m))
    }

    pub fn message_box(title: &str, text: &str) {
        let (t, x) = (HSTRING::from(title), HSTRING::from(text));
        unsafe {
            MessageBoxW(
                None,
                PCWSTR(x.as_ptr()),
                PCWSTR(t.as_ptr()),
                MB_OK | MB_ICONINFORMATION,
            );
        }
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
    fn t7_a_second_holder_of_the_app_mutex_is_told_another_runs() {
        let name = format!(r"Local\ClearCache-test-{}", std::process::id());
        let first = one_app(&name).unwrap();
        assert!(first.is_some());
        assert!(one_app(&name).unwrap().is_none(), "a second copy");
        drop(first);
        assert!(
            one_app(&name).unwrap().is_some(),
            "free again once the first ends"
        );
        assert!(app_mutex_name().starts_with(r"Local\ClearCache-S-1-5-"));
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

    // ----- the user's quarantine folder (S4) -----

    use crate::core::testzone::{fixture, junction};

    fn w() -> DiskWrite {
        begin().expect("tests run unelevated")
    }

    #[test]
    fn s4_judge_user_folder() {
        let sid = "S-1-5-21-1-2-3-1001";
        let ok = format!("O:{sid}D:P(A;OICI;FA;;;{sid})(A;OICI;FA;;;SY)");
        assert_eq!(judge_user_folder(&ok, sid), FolderVerdict::Ok);
        // Auto-inherit flags and either order are the same DACL.
        let pai = format!("O:{sid}D:PAI(A;OICI;FA;;;SY)(A;OICI;FA;;;{sid})");
        assert_eq!(judge_user_folder(&pai, sid), FolderVerdict::Ok);
        for changed in [
            format!("O:{sid}D:(A;OICI;FA;;;{sid})(A;OICI;FA;;;SY)"),
            format!("O:{sid}D:P(A;OICI;FA;;;{sid})(A;OICI;FA;;;SY)(A;OICI;FA;;;BU)"),
            format!("O:{sid}D:P(A;OICI;FA;;;{sid})"),
            format!("O:{sid}D:PAI(A;OICI;FA;;;{sid})(A;OICIID;FA;;;SY)"),
        ] {
            assert_eq!(
                judge_user_folder(&changed, sid),
                FolderVerdict::RepairDacl,
                "{changed}"
            );
        }
        for refused in [
            format!("O:S-1-5-21-9-9-9-500D:P(A;OICI;FA;;;{sid})(A;OICI;FA;;;SY)"),
            format!("O:BAD:P(A;OICI;FA;;;{sid})(A;OICI;FA;;;SY)"),
            "garbage".to_string(),
        ] {
            assert!(
                matches!(judge_user_folder(&refused, sid), FolderVerdict::Refuse(_)),
                "{refused}"
            );
        }
    }

    #[test]
    fn s4_user_folder_has_the_sid_and_a_protected_dacl() {
        let fx = fixture();
        let root = fx.path().join("ClearCache_Quarantine");
        let sid = user_sid().unwrap();
        let f = open_user_folder(&w(), &root).unwrap();
        assert_eq!(f.path(), root.join(&sid));
        let sddl = fsops::security_sddl(f.dir()).unwrap();
        assert_eq!(judge_user_folder(&sddl, &sid), FolderVerdict::Ok, "{sddl}");
        assert!(
            !sddl.contains(";;;BU)") && !sddl.contains(";;;BA)"),
            "{sddl}"
        );
        // The root keeps inherited security, so other users can make their own folders.
        let above = fsops::hold_chain(&root).unwrap();
        let root_sddl = fsops::security_sddl(above.dir()).unwrap();
        assert!(!root_sddl.contains("D:P"), "{root_sddl}");
        drop((f, above));
        // Opening again finds the same folder.
        assert_eq!(
            open_user_folder(&w(), &root).unwrap().path(),
            root.join(&sid)
        );
    }

    #[test]
    fn s4_changed_dacl_on_the_users_folder_is_put_back() {
        let fx = fixture();
        let root = fx.path().join("q");
        let sid = user_sid().unwrap();
        drop(open_user_folder(&w(), &root).unwrap());
        let open = SecurityDescriptor::from_sddl(&format!(
            "D:(A;OICI;FA;;;{sid})(A;OICI;FA;;;SY)(A;OICI;FA;;;BU)"
        ))
        .unwrap();
        let chain = fsops::hold_chain(&root).unwrap();
        fsops::set_protected_dacl(&w(), chain.dir(), OsStr::new(&sid), &open).unwrap();
        drop(chain);
        let f = open_user_folder(&w(), &root).unwrap();
        let sddl = fsops::security_sddl(f.dir()).unwrap();
        assert_eq!(judge_user_folder(&sddl, &sid), FolderVerdict::Ok, "{sddl}");
    }

    #[test]
    fn s4_a_link_on_the_way_refuses_everything() {
        let fx = fixture();
        let sid = user_sid().unwrap();
        std::fs::create_dir_all(fx.path().join("elsewhere")).unwrap();
        // The user's folder is a junction.
        std::fs::create_dir_all(fx.path().join("q1")).unwrap();
        junction(
            &fx.path().join("q1").join(&sid),
            &fx.path().join("elsewhere"),
        );
        assert!(matches!(
            open_user_folder(&w(), &fx.path().join("q1")),
            Err(GuardError::Folder(_))
        ));
        // The root is a junction.
        junction(&fx.path().join("q2"), &fx.path().join("elsewhere"));
        assert!(matches!(
            open_user_folder(&w(), &fx.path().join("q2")),
            Err(GuardError::Folder(_))
        ));
        // A folder above the root is a junction.
        junction(&fx.path().join("j"), &fx.path().join("elsewhere"));
        assert!(matches!(
            open_user_folder(&w(), &fx.path().join(r"j\q")),
            Err(GuardError::Folder(_))
        ));
        // Nothing was made through the links.
        assert_eq!(
            std::fs::read_dir(fx.path().join("elsewhere"))
                .unwrap()
                .count(),
            0
        );
    }

    #[test]
    fn t2_debug_root_outside_the_testzone_is_refused_before_anything_is_made() {
        if !cfg!(debug_assertions) {
            return;
        }
        let root = Path::new(r"C:\ClearCache_T2_must_not_exist\ClearCache_Quarantine");
        assert!(matches!(
            open_user_folder(&w(), root),
            Err(GuardError::Folder(_))
        ));
        assert!(!root.parent().unwrap().exists());
    }

    #[test]
    fn t2_day_folder_is_made_once_and_named_as_a_day() {
        let fx = fixture();
        let f = open_user_folder(&w(), &fx.path().join("q")).unwrap();
        drop(f.day_dir(&w(), "2026-12-29").unwrap());
        drop(f.day_dir(&w(), "2026-12-29").unwrap());
        assert!(f.path().join("2026-12-29").is_dir());
        for bad in [
            "2026-1-29",
            "..",
            "2026-12-29x",
            "abcd-ef-gh",
            r"2026\12\29",
        ] {
            assert!(f.day_dir(&w(), bad).is_err(), "{bad}");
        }
    }
}
