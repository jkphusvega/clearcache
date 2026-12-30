//! Name matching for app data folders. Only for comparing names, never paths (조심할 점 14).
//!
//! The two mistakes cost differently: a wrong "설치됨" only makes the note less useful, a wrong
//! "설치 흔적 없음" may lead the user to clear data an app still uses. So every rule here leans
//! to "matches": anything close enough is the same app.

use super::data::AppsData;

/// Words at the end of a name that say nothing about which app it is.
const SUFFIXES: &[&str] = &[
    "inc",
    "ltd",
    "llc",
    "corp",
    "corporation",
    "co",
    "gmbh",
    "studios",
    "studio",
    "games",
    "entertainment",
    "software",
    "interactive",
    "주식회사",
    "주",
];

/// Version and build words: `v1`, `x64`, `64bit`, numbers.
fn is_version(w: &str) -> bool {
    let digits_after_v = w
        .strip_prefix('v')
        .is_some_and(|r| !r.is_empty() && r.bytes().all(|b| b.is_ascii_digit()));
    w.bytes().all(|b| b.is_ascii_digit())
        || digits_after_v
        || matches!(
            w,
            "x64" | "x86" | "bit" | "64bit" | "32bit" | "win64" | "win32" | "amd64"
        )
}

/// NFKC (full-width letters, compatibility forms) through `NormalizeString`; the text as it
/// is when that fails.
fn nfkc(s: &str) -> String {
    use windows::Win32::Globalization::{NormalizationKC, NormalizeString};
    let src: Vec<u16> = s.encode_utf16().collect();
    if src.is_empty() {
        return String::new();
    }
    let mut dst = vec![0u16; src.len() * 3 + 16];
    let n = unsafe { NormalizeString(NormalizationKC, &src, Some(&mut dst)) };
    if n <= 0 {
        return s.to_string();
    }
    String::from_utf16_lossy(&dst[..n as usize])
}

/// How much of a name a text is: a Hangul or other wide letter carries about as much as two
/// Latin ones (`넥슨` is as telling as `nexon`), so length rules count it twice.
pub fn weight(s: &str) -> usize {
    s.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum()
}

/// Lowercase words of letters and digits (Hangul included).
fn raw_words(s: &str) -> Vec<String> {
    nfkc(s)
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

/// The words that name the app: versions and company suffixes removed. When that leaves fewer
/// than 3 letters (by `weight`), the words before removal (`EA Games` stays `eagames`).
pub fn words(s: &str) -> Vec<String> {
    let all = raw_words(s);
    let mut kept: Vec<String> = all.iter().filter(|w| !is_version(w)).cloned().collect();
    // Company words only at the end (`Visual Studio Code` keeps `studio`), and the Korean
    // company mark also in front (`(주)넥슨`).
    while kept.last().is_some_and(|w| SUFFIXES.contains(&w.as_str())) {
        kept.pop();
    }
    while kept
        .first()
        .is_some_and(|w| matches!(w.as_str(), "주" | "주식회사"))
    {
        kept.remove(0);
    }
    if weight(&kept.concat()) < 3 {
        all
    } else {
        kept
    }
}

/// Comparison form: the words joined (`Microsoft Visual Studio Code` → `microsoftvisualstudiocode`).
pub fn normalize(s: &str) -> String {
    words(s).concat()
}

/// `{8-4-4-4-12}`, a long hex or digit run, a hash: no app name in it.
fn looks_like_id(s: &str) -> bool {
    let t = s.trim_matches(|c| c == '{' || c == '}');
    let hex = |p: &str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_hexdigit());
    let parts: Vec<&str> = t.split('-').collect();
    let guid = parts.len() == 5
        && parts.iter().map(|p| p.len()).eq([8, 4, 4, 4, 12])
        && parts.iter().all(|p| hex(p));
    let compact: String = t.chars().filter(|c| *c != '-' && *c != '_').collect();
    guid || (compact.len() >= 12 && hex(&compact))
}

/// Why a folder name cannot be matched by name, if it cannot.
pub fn unusable(name: &str, data: &AppsData) -> Option<&'static str> {
    if looks_like_id(name) {
        return Some("이름이 식별 번호 모양이라 판단할 수 없음");
    }
    let n = normalize(name);
    if weight(&n) < 3 {
        return Some("이름이 너무 짧아 판단할 수 없음");
    }
    if data.generic.iter().any(|g| normalize(g) == n) {
        return Some("흔한 이름이라 판단할 수 없음");
    }
    None
}

/// `name` and every alias in its groups (`Nexon` → `Nexon`, `넥슨`).
pub fn with_aliases<'a>(name: &'a str, data: &'a AppsData) -> Vec<&'a str> {
    let n = normalize(name);
    let mut out = vec![name];
    for group in &data.aliases {
        if group.iter().any(|a| normalize(a) == n) {
            out.extend(
                group
                    .iter()
                    .map(String::as_str)
                    .filter(|a| normalize(a) != n),
            );
        }
    }
    out
}

/// Two names are the same app: equal; one inside the other with the shorter 4 letters or
/// more; or half the words (3 letters or more) of the shorter one shared.
pub fn same_app(a: &str, b: &str) -> bool {
    let (na, nb) = (normalize(a), normalize(b));
    if weight(&na) < 3 || weight(&nb) < 3 {
        return false;
    }
    if na == nb {
        return true;
    }
    let (short, long) = if weight(&na) <= weight(&nb) {
        (&na, &nb)
    } else {
        (&nb, &na)
    };
    if weight(short) >= 4 && long.contains(short.as_str()) {
        return true;
    }
    let big = |s: &str| -> Vec<String> {
        let mut v: Vec<String> = words(s).into_iter().filter(|w| weight(w) >= 3).collect();
        v.sort();
        v.dedup();
        v
    };
    let (wa, wb) = (big(a), big(b));
    let fewer = wa.len().min(wb.len());
    if fewer == 0 {
        return false;
    }
    let shared = wa.iter().filter(|w| wb.contains(w)).count();
    shared * 2 >= fewer
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::apps::data;

    #[test]
    fn apps_normalize_drops_versions_suffixes_and_punctuation() {
        let cases = [
            ("Microsoft Visual Studio Code", "microsoftvisualstudiocode"),
            ("Some_Game-v2 (64-bit)", "somegame"),
            ("Nexon Co., Ltd.", "nexon"),
            ("넥슨 주식회사", "넥슨"),
            ("(주)넥슨", "넥슨"),
            ("Ｆｕｌｌ　Ｗｉｄｔｈ", "fullwidth"),
            ("EA Games", "eagames"),
            ("2024", "2024"),
            ("Unity Technologies", "unitytechnologies"),
        ];
        for (input, want) in cases {
            assert_eq!(normalize(input), want, "{input}");
        }
    }

    #[test]
    fn apps_same_app_leans_to_matching() {
        let yes = [
            ("Code", "Microsoft Visual Studio Code"),
            ("discord", "Discord"),
            ("Some Game", "SomeGame"),
            ("Riot Client", "Riot Games Client"),
            ("Far Cry 5", "Far Cry 6"),
            ("Battle.net", "Battle.net Launcher"),
        ];
        for (a, b) in yes {
            assert!(same_app(a, b), "{a} ~ {b}");
        }
        let no = [
            ("Obs", "Bob's Game"),
            ("abc", "abcd"), // shorter than 4 letters inside another
            ("Spotify", "Steam"),
            ("ab", "ab"),
        ];
        for (a, b) in no {
            assert!(!same_app(a, b), "{a} !~ {b}");
        }
    }

    #[test]
    fn apps_unusable_names_and_aliases() {
        let d = data::builtin().data.unwrap();
        for n in [
            "{3F2504E0-4F89-11D3-9A0C-0305E82C3301}",
            "3f2504e04f8911d39a0c",
            "ab",
            "Cache",
            "CrashReports",
            "Unity",
            "logs",
        ] {
            assert!(unusable(n, &d).is_some(), "{n}");
        }
        for n in ["Nexon", "Discord", "Some Game"] {
            assert_eq!(unusable(n, &d), None, "{n}");
        }
        assert_eq!(with_aliases("NEXON", &d), ["NEXON", "넥슨"]);
        assert_eq!(with_aliases("넥슨", &d), ["넥슨", "Nexon"]);
        assert_eq!(with_aliases("Discord", &d), ["Discord"]);
    }
}
