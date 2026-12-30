//! "구글에서 검색" on a row the app could not place (L8): the user looks the folder up
//! themselves. Only the folder's own name leaves the device, and only on their press; never
//! its path or the installed-app list.

use super::link::AppLink;

/// The rows that offer it: "판단 못함" and "설치 흔적 없음".
pub fn offered(link: Option<&AppLink>) -> bool {
    matches!(
        link,
        Some(AppLink::Unknown { .. } | AppLink::NoTrace { .. })
    )
}

/// A Google search for `"<name>" AppData`, the name percent-encoded as UTF-8 so nothing in it
/// can change the address.
pub fn url(name: &str) -> String {
    let mut out = String::from("https://www.google.com/search?q=");
    for b in format!("\"{name}\" AppData").bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Opens an address in the default browser.
pub fn open(url: &str) -> Result<(), String> {
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let r = unsafe {
        ShellExecuteW(
            None,
            &HSTRING::from("open"),
            &HSTRING::from(url),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    // ShellExecute reports success as a value above 32.
    if r.0 as isize > 32 {
        Ok(())
    } else {
        Err("브라우저를 열지 못했습니다".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apps_search_url_encodes_the_name() {
        assert_eq!(
            url("ms-playwright"),
            "https://www.google.com/search?q=%22ms-playwright%22+AppData"
        );
        // Nothing in a name escapes the query: `&`, `#`, `/`, `%` are encoded; Hangul as UTF-8.
        assert_eq!(
            url("a&b#c/d%"),
            "https://www.google.com/search?q=%22a%26b%23c%2Fd%25%22+AppData"
        );
        assert_eq!(
            url("넥슨"),
            "https://www.google.com/search?q=%22%EB%84%A5%EC%8A%A8%22+AppData"
        );
    }

    #[test]
    fn apps_search_only_for_unplaced_rows() {
        let unknown = AppLink::Unknown { why: "x".into() };
        let no_trace = AppLink::NoTrace {
            unchanged_days: None,
            sources: vec![],
            unsupported_launchers: vec![],
            save_files: 0,
            save_example: None,
        };
        let installed = AppLink::InstallDir {
            name: "X".into(),
            via: crate::core::apps::AppSource::Uninstall,
        };
        assert!(offered(Some(&unknown)) && offered(Some(&no_trace)));
        assert!(!offered(Some(&installed)) && !offered(None));
    }
}
