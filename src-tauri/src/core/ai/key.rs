//! The Gemini API key (plan U2, D4, D5). It comes from the clipboard straight into Rust, is kept
//! in Windows Credential Manager, and never reaches the screen, a log or an error line.

use super::client::{self, KeyCheck, Transport};

/// Credential Manager target. The debug build keeps its own, like its own record file.
pub const TARGET: &str = if cfg!(debug_assertions) {
    "ClearCache-debug/GeminiApiKey"
} else {
    "ClearCache/GeminiApiKey"
};

/// Where the key is kept, so tests never touch Credential Manager.
pub trait KeyStore: Send + Sync {
    fn read(&self) -> Result<Option<String>, String>;
    fn write(&self, key: &str) -> Result<(), String>;
    fn delete(&self) -> Result<(), String>;
}

/// The clipboard, so tests never touch it.
pub trait Clipboard {
    fn text(&self) -> Result<Option<String>, String>;
    /// Empties the clipboard if it still holds exactly `text`; whether it did.
    fn clear_if(&self, text: &str) -> Result<bool, String>;
}

/// A Gemini key's shape, once surrounding space is trimmed: `AIza` and 35 of
/// `A-Z a-z 0-9 _ -` (39 in all), or the newer `AQ.` and then `A-Z a-z 0-9 _ - .` (20 to
/// 200 in all). Anything else is never sent to Google: a token or file name copied by mistake
/// would leave the device in the check (audit M5 P-8). Nothing about the content is ever
/// repeated back.
pub fn shape(s: &str) -> Option<&str> {
    let k = s.trim();
    let plain = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-');
    let ok = if let Some(rest) = k.strip_prefix("AIza") {
        rest.len() == 35 && rest.bytes().all(plain)
    } else if let Some(rest) = k.strip_prefix("AQ.") {
        (20..=200).contains(&k.len()) && rest.bytes().all(|b| plain(b) || b == b'.')
    } else {
        false
    };
    ok.then_some(k)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    /// The clipboard still held the key and was emptied.
    pub clipboard_cleared: bool,
}

/// [클립보드의 키 저장]: reads the clipboard, checks the key with Google (D5), stores it, then
/// empties the clipboard if it still holds the key. Nothing is stored unless the check passes.
pub fn save_from_clipboard(
    clip: &dyn Clipboard,
    store: &dyn KeyStore,
    net: &dyn Transport,
) -> Result<Saved, String> {
    let text = clip
        .text()
        .map_err(|_| "클립보드를 읽지 못했습니다. 다시 누르세요.".to_string())?
        .ok_or_else(|| "클립보드에 글자가 없습니다. API 키를 복사한 뒤 누르세요.".to_string())?;
    let key = shape(&text).ok_or_else(|| {
        "클립보드의 내용이 Gemini API 키 모양이 아닙니다(AIza… 또는 AQ.…). 키만 복사해 주세요."
            .to_string()
    })?;
    match client::check_key(net, key) {
        KeyCheck::Ok => {}
        KeyCheck::Refused => {
            return Err("Google이 이 키를 거부했습니다. 저장하지 않았습니다.".into())
        }
        KeyCheck::Unreachable => {
            return Err(
                "키를 확인하지 못했습니다(인터넷 연결을 확인하세요). 저장하지 않았습니다.".into(),
            )
        }
        KeyCheck::Status(404) => {
            return Err(format!(
                "Google에서 모델({})을 찾지 못했습니다. 앱을 업데이트해야 할 수 있습니다. 저장하지 않았습니다.",
                super::request::MODEL
            ))
        }
        KeyCheck::Status(429) => {
            return Err("요청 한도에 걸렸습니다. 잠시 뒤 다시 누르세요. 저장하지 않았습니다.".into())
        }
        KeyCheck::Status(code) => {
            return Err(format!(
                "키를 확인하지 못했습니다(Google 응답 {code}). 저장하지 않았습니다."
            ))
        }
    }
    store
        .write(key)
        .map_err(|_| "키를 Windows 자격 증명 관리자에 저장하지 못했습니다.".to_string())?;
    Ok(Saved {
        clipboard_cleared: clip.clear_if(&text).unwrap_or(false),
    })
}

/// Credential Manager, generic credential `TARGET` for this user on this machine.
pub struct CredStore;

impl KeyStore for CredStore {
    fn read(&self) -> Result<Option<String>, String> {
        win::read(TARGET)
    }
    fn write(&self, key: &str) -> Result<(), String> {
        win::write(TARGET, key)
    }
    fn delete(&self) -> Result<(), String> {
        win::delete(TARGET)
    }
}

pub struct SystemClipboard;

impl Clipboard for SystemClipboard {
    fn text(&self) -> Result<Option<String>, String> {
        win::clipboard(|| Ok(win::clipboard_text()))
    }
    fn clear_if(&self, text: &str) -> Result<bool, String> {
        win::clipboard(|| {
            if win::clipboard_text().as_deref() == Some(text) {
                win::empty_clipboard()?;
                Ok(true)
            } else {
                Ok(false)
            }
        })
    }
}

mod win {
    use windows::core::{HSTRING, PWSTR};
    use windows::Win32::Foundation::{ERROR_NOT_FOUND, HANDLE, HGLOBAL};
    use windows::Win32::Security::Credentials::{
        CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_FLAGS,
        CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC,
    };
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard,
    };
    use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};

    const CF_UNICODETEXT: u32 = 13;

    fn not_found(e: &windows::core::Error) -> bool {
        e.code() == ERROR_NOT_FOUND.to_hresult()
    }

    pub fn read(target: &str) -> Result<Option<String>, String> {
        let name = HSTRING::from(target);
        let mut cred: *mut CREDENTIALW = std::ptr::null_mut();
        // SAFETY: `cred` receives a buffer CredFree releases below.
        match unsafe { CredReadW(&name, CRED_TYPE_GENERIC, None, &mut cred) } {
            Err(e) if not_found(&e) => return Ok(None),
            Err(_) => return Err("자격 증명을 읽지 못했습니다".into()),
            Ok(()) => {}
        }
        // SAFETY: CredReadW succeeded, so `cred` points at a valid credential whose blob is
        // `CredentialBlobSize` bytes.
        let key = unsafe {
            let c = &*cred;
            let blob = if c.CredentialBlob.is_null() {
                &[][..]
            } else {
                std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize)
            };
            let k = String::from_utf8(blob.to_vec()).ok();
            CredFree(cred as *const _);
            k
        };
        Ok(key.filter(|k| !k.is_empty()))
    }

    pub fn write(target: &str, key: &str) -> Result<(), String> {
        let mut name: Vec<u16> = target.encode_utf16().chain([0]).collect();
        let mut user: Vec<u16> = "ClearCache".encode_utf16().chain([0]).collect();
        let mut blob = key.as_bytes().to_vec();
        let cred = CREDENTIALW {
            Flags: CRED_FLAGS(0),
            Type: CRED_TYPE_GENERIC,
            TargetName: PWSTR(name.as_mut_ptr()),
            CredentialBlobSize: blob.len() as u32,
            CredentialBlob: blob.as_mut_ptr(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            UserName: PWSTR(user.as_mut_ptr()),
            ..Default::default()
        };
        // SAFETY: every pointer in `cred` lives until the call returns.
        let r = unsafe { CredWriteW(&cred, 0) };
        blob.fill(0);
        r.map_err(|_| "자격 증명을 저장하지 못했습니다".into())
    }

    pub fn delete(target: &str) -> Result<(), String> {
        let name = HSTRING::from(target);
        // SAFETY: plain call with a valid string.
        match unsafe { CredDeleteW(&name, CRED_TYPE_GENERIC, None) } {
            Ok(()) => Ok(()),
            Err(e) if not_found(&e) => Ok(()),
            Err(_) => Err("자격 증명을 지우지 못했습니다".into()),
        }
    }

    /// Runs `f` with the clipboard open, trying a few times while another program holds it.
    pub fn clipboard<T>(f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
        let mut opened = false;
        for _ in 0..10 {
            // SAFETY: plain call; closed below.
            if unsafe { OpenClipboard(None) }.is_ok() {
                opened = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        if !opened {
            return Err("클립보드를 열지 못했습니다".into());
        }
        let r = f();
        // SAFETY: opened above.
        let _ = unsafe { CloseClipboard() };
        r
    }

    /// The clipboard's text; call with the clipboard open.
    pub fn clipboard_text() -> Option<String> {
        // SAFETY: the clipboard is open; the handle is locked, read within its size, unlocked.
        unsafe {
            let h: HANDLE = GetClipboardData(CF_UNICODETEXT).ok()?;
            let g = HGLOBAL(h.0);
            let p = GlobalLock(g) as *const u16;
            if p.is_null() {
                return None;
            }
            let max = GlobalSize(g) / 2;
            let mut len = 0;
            while len < max && *p.add(len) != 0 {
                len += 1;
            }
            let s = String::from_utf16(std::slice::from_raw_parts(p, len)).ok();
            let _ = GlobalUnlock(g);
            s
        }
    }

    pub fn empty_clipboard() -> Result<(), String> {
        // SAFETY: the clipboard is open.
        unsafe { EmptyClipboard() }.map_err(|_| "클립보드를 비우지 못했습니다".into())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::core::ai::client::tests::{ok, FakeTransport};
    use crate::core::ai::client::NetError;
    use std::sync::Mutex;

    #[derive(Default)]
    pub(crate) struct FakeKeyStore {
        pub key: Mutex<Option<String>>,
        pub fail: bool,
    }

    impl KeyStore for FakeKeyStore {
        fn read(&self) -> Result<Option<String>, String> {
            Ok(self.key.lock().unwrap().clone())
        }
        fn write(&self, key: &str) -> Result<(), String> {
            if self.fail {
                return Err("x".into());
            }
            *self.key.lock().unwrap() = Some(key.into());
            Ok(())
        }
        fn delete(&self) -> Result<(), String> {
            *self.key.lock().unwrap() = None;
            Ok(())
        }
    }

    struct FakeClip(Mutex<Option<String>>);

    impl Clipboard for FakeClip {
        fn text(&self) -> Result<Option<String>, String> {
            Ok(self.0.lock().unwrap().clone())
        }
        fn clear_if(&self, text: &str) -> Result<bool, String> {
            let mut c = self.0.lock().unwrap();
            if c.as_deref() == Some(text) {
                *c = None;
                return Ok(true);
            }
            Ok(false)
        }
    }

    // Made up, and written in pieces so secret scanners do not take it for a real key.
    const KEY: &str = concat!("AI", "za", "SyA-0123456789abcdefghijklmnopqrstu");

    #[test]
    fn m5_key_shape() {
        assert_eq!(shape(KEY), Some(KEY));
        assert_eq!(shape(&format!("  {KEY}\r\n")), Some(KEY));
        let newer = concat!("AQ", ".Ab8RN6Jx0123456789abcdefghijklmnop_-");
        assert_eq!(shape(newer), Some(newer));
        for bad in [
            "",
            "short_key_123",
            &"a".repeat(201),
            "AIzaSyA 0123456789abcdefghijklmnop",
            "AIzaSyA/0123456789abcdefghijklmnop",
            "AIzaSyA:0123456789abcdefghijklmnop",
            // Audit M5 P-8: other secrets and file names of a similar look never go out.
            "AIzaSyA-0123456789abcdefghijklmnopqrs",
            "AIzaSyA.0123456789abcdefghijklmnopqrst",
            "ghp_0123456789abcdefghijklmnopqrstuvwxyzAB",
            "sk-proj-0123456789abcdefghijklmnop",
            "contract.Hong_Gildong.2026-final.docx",
            "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJ1c2VyIn0.c2lnbmF0dXJlX19fX19f",
            "AQ.short",
            "그냥 복사한 아무 글자입니다 그냥 복사한 아무 글자",
            &format!("{KEY}\n{KEY}"),
        ] {
            assert_eq!(shape(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn m5_save_checks_then_stores_then_clears() {
        let clip = FakeClip(Mutex::new(Some(format!("{KEY}\n"))));
        let store = FakeKeyStore::default();
        let net = FakeTransport::new(vec![ok(200, "{}".into())]);
        let saved = save_from_clipboard(&clip, &store, &net).unwrap();
        assert!(saved.clipboard_cleared);
        assert_eq!(store.key.lock().unwrap().as_deref(), Some(KEY));
        assert_eq!(*clip.0.lock().unwrap(), None);
        assert_eq!(net.sent.lock().unwrap()[0].1, KEY);
    }

    #[test]
    fn m5_save_refuses_without_storing() {
        type Case = (
            Option<String>,
            Vec<Result<client::Reply, NetError>>,
            &'static str,
        );
        let cases: Vec<Case> = vec![
            (None, vec![], "글자가 없습니다"),
            (Some("hello world".into()), vec![], "모양이 아닙니다"),
            (
                Some(KEY.into()),
                vec![ok(400, "API_KEY_INVALID".into())],
                "거부",
            ),
            (
                Some(KEY.into()),
                vec![Err(NetError::Connect)],
                "확인하지 못했습니다",
            ),
        ];
        for (text, replies, want) in cases {
            let clip = FakeClip(Mutex::new(text.clone()));
            let store = FakeKeyStore::default();
            let net = FakeTransport::new(replies);
            let err = save_from_clipboard(&clip, &store, &net).unwrap_err();
            assert!(err.contains(want), "{err}");
            assert!(!err.contains(KEY) && !err.contains("hello"), "{err}");
            assert_eq!(*store.key.lock().unwrap(), None);
            // The clipboard is left as it was.
            assert_eq!(*clip.0.lock().unwrap(), text);
        }
        // A store failure keeps the clipboard too.
        let clip = FakeClip(Mutex::new(Some(KEY.into())));
        let store = FakeKeyStore {
            fail: true,
            ..Default::default()
        };
        let net = FakeTransport::new(vec![ok(200, "{}".into())]);
        assert!(save_from_clipboard(&clip, &store, &net).is_err());
        assert_eq!(clip.0.lock().unwrap().as_deref(), Some(KEY));
    }

    #[test]
    fn m5_debug_build_has_its_own_target() {
        assert_eq!(TARGET, "ClearCache-debug/GeminiApiKey");
    }
}
