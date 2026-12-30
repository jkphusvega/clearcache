//! Valve KeyValues text (`libraryfolders.vdf`, `appmanifest_*.acf`). Release builds abort on a
//! panic, so a broken file must come back as an error, never a panic: no indexing, a nesting
//! limit, and the caller reads at most `MAX_BYTES` (조심할 점 11).

pub const MAX_BYTES: u64 = 16 * 1024 * 1024;
pub const MAX_DEPTH: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Vdf {
    Str(String),
    Obj(Vec<(String, Vdf)>),
}

impl Vdf {
    /// The first child named `key` (case-insensitive, as Steam reads them).
    pub fn get(&self, key: &str) -> Option<&Vdf> {
        match self {
            Vdf::Obj(items) => items
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(key))
                .map(|(_, v)| v),
            Vdf::Str(_) => None,
        }
    }

    pub fn str(&self) -> Option<&str> {
        match self {
            Vdf::Str(s) => Some(s),
            Vdf::Obj(_) => None,
        }
    }

    pub fn items(&self) -> &[(String, Vdf)] {
        match self {
            Vdf::Obj(items) => items,
            Vdf::Str(_) => &[],
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Tok {
    Str(String),
    Open,
    Close,
}

struct Lexer<'a> {
    chars: std::iter::Peekable<std::str::Chars<'a>>,
}

impl Lexer<'_> {
    fn next(&mut self) -> Result<Option<Tok>, String> {
        loop {
            let Some(&c) = self.chars.peek() else {
                return Ok(None);
            };
            match c {
                c if c.is_whitespace() => {
                    self.chars.next();
                }
                '/' => {
                    self.chars.next();
                    if self.chars.peek() != Some(&'/') {
                        return Err("'/' 하나만 있음".into());
                    }
                    for c in self.chars.by_ref() {
                        if c == '\n' {
                            break;
                        }
                    }
                }
                // A platform condition after a value (`[$WIN32]`): ignored.
                '[' => {
                    for c in self.chars.by_ref() {
                        if c == ']' {
                            break;
                        }
                    }
                }
                '{' => {
                    self.chars.next();
                    return Ok(Some(Tok::Open));
                }
                '}' => {
                    self.chars.next();
                    return Ok(Some(Tok::Close));
                }
                '"' => {
                    self.chars.next();
                    let mut s = String::new();
                    loop {
                        match self.chars.next() {
                            None => return Err("따옴표가 닫히지 않음".into()),
                            Some('"') => break,
                            Some('\\') => match self.chars.next() {
                                Some('n') => s.push('\n'),
                                Some('t') => s.push('\t'),
                                Some(other) => s.push(other),
                                None => return Err("따옴표가 닫히지 않음".into()),
                            },
                            Some(other) => s.push(other),
                        }
                    }
                    return Ok(Some(Tok::Str(s)));
                }
                _ => {
                    let mut s = String::new();
                    while let Some(&c) = self.chars.peek() {
                        if c.is_whitespace() || matches!(c, '{' | '}' | '"') {
                            break;
                        }
                        s.push(c);
                        self.chars.next();
                    }
                    return Ok(Some(Tok::Str(s)));
                }
            }
        }
    }
}

/// The whole text as one object of its top-level keys.
pub fn parse(text: &str) -> Result<Vdf, String> {
    let mut lx = Lexer {
        chars: text.trim_start_matches('\u{feff}').chars().peekable(),
    };
    let items = body(&mut lx, 0, false)?;
    Ok(Vdf::Obj(items))
}

fn body(lx: &mut Lexer, depth: usize, nested: bool) -> Result<Vec<(String, Vdf)>, String> {
    if depth > MAX_DEPTH {
        return Err("너무 깊음".into());
    }
    let mut items = Vec::new();
    loop {
        let key = match lx.next()? {
            None if nested => return Err("'}'가 빠짐".into()),
            None => return Ok(items),
            Some(Tok::Close) if nested => return Ok(items),
            Some(Tok::Close) => return Err("짝 없는 '}'".into()),
            Some(Tok::Open) => return Err("이름 없는 '{'".into()),
            Some(Tok::Str(k)) => k,
        };
        let value = match lx.next()? {
            Some(Tok::Str(v)) => Vdf::Str(v),
            Some(Tok::Open) => Vdf::Obj(body(lx, depth + 1, true)?),
            Some(Tok::Close) | None => return Err(format!("{key}: 값이 없음")),
        };
        items.push((key, value));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIBRARIES: &str = r#"
"libraryfolders"
{
	"0"
	{
		"path"		"C:\\Program Files (x86)\\Steam"
		"label"		""
		"apps"
		{
			"228980"		"423906442"
		}
	}
	// a comment
	"1"
	{
		"path"		"E:\\SteamLibrary"
	}
}
"#;

    #[test]
    fn apps_vdf_reads_steam_files() {
        let v = parse(LIBRARIES).unwrap();
        let libs = v.get("LibraryFolders").unwrap();
        let paths: Vec<&str> = libs
            .items()
            .iter()
            .filter_map(|(_, l)| l.get("path")?.str())
            .collect();
        assert_eq!(paths, [r"C:\Program Files (x86)\Steam", r"E:\SteamLibrary"]);
        let acf = parse("\"AppState\" { \"name\" \"Some \\\"Game\\\"\" installdir Game [$WIN32] }")
            .unwrap();
        let app = acf.get("appstate").unwrap();
        assert_eq!(app.get("name").unwrap().str(), Some("Some \"Game\""));
        assert_eq!(app.get("installdir").unwrap().str(), Some("Game"));
    }

    #[test]
    fn apps_vdf_broken_input_is_an_error() {
        for bad in [
            "\"a\" {",
            "\"a\" { \"b\" }",
            "}",
            "{",
            "\"a\" \"b",
            "\"a\"",
            "\"a\" / \"b\"",
            &"\"a\" {".repeat(MAX_DEPTH + 2),
        ] {
            assert!(parse(bad).is_err(), "{bad:.40}");
        }
        assert_eq!(parse("").unwrap(), Vdf::Obj(vec![]));
    }

    /// 조심할 점 11: random and cut input never panics (release builds abort on a panic).
    #[test]
    fn apps_vdf_random_input_never_panics() {
        let alphabet: Vec<char> = "\"{}\\/[]$ \t\nab한\u{feff}".chars().collect();
        let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut rnd = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for _ in 0..5000 {
            let len = (rnd() % 64) as usize;
            let s: String = (0..len)
                .map(|_| alphabet[(rnd() % alphabet.len() as u64) as usize])
                .collect();
            let _ = parse(&s);
        }
        for cut in 0..LIBRARIES.len() {
            if LIBRARIES.is_char_boundary(cut) {
                let _ = parse(&LIBRARIES[..cut]);
            }
        }
    }
}
