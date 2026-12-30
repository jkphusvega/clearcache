//! One module per place installed apps are listed. Each returns what it found and how reading
//! went; none stops another (a failure is a state, never a panic or an early return of the
//! whole inventory). Install locations come back as raw text: `inventory` resolves and filters
//! them in one place (R2-15).

pub mod extra;
pub mod games;
pub mod programs;
pub mod shortcuts;
pub mod steam;
pub mod uninstall;

use std::path::Path;

use super::env::AppEnv;
use super::{AppSource, SourceState};

/// Top folders of one install folder checked for a `Binaries` folder.
const MAX_TOP_DIRS: usize = 16;

/// The names a game's install folder gives (M4b audit P-3): the programs at its top
/// (`FactoryGame.exe`) and the folders that hold a `Binaries` folder, an Unreal project whose
/// name the data folder in `%LOCALAPPDATA%` uses (`Pal`, `FSD`). A launcher's list says neither.
/// A folder that is not there adds nothing; one that cannot be read makes the source partial,
/// since that game's names are then missing.
pub fn add_install_names(env: &dyn AppEnv, out: &mut SourceOut) {
    let mut misses = Misses::default();
    for e in &mut out.entries {
        for dir in e.dirs.clone() {
            let dir = Path::new(&dir);
            let items = match env.list_dir(dir) {
                Ok(Some(i)) => i,
                Ok(None) => continue,
                Err(err) => {
                    misses.add(format!("{}: {err}", dir.display()));
                    continue;
                }
            };
            let add = |list: &mut Vec<String>, name: String| {
                if !list.iter().any(|x| x.eq_ignore_ascii_case(&name)) {
                    list.push(name);
                }
            };
            for item in items.iter().filter(|i| !i.is_dir) {
                if let Some(x) = exe_base(&item.name) {
                    add(&mut e.exe_names, x);
                }
            }
            let tops = items
                .iter()
                .filter(|i| i.is_dir && !i.name.eq_ignore_ascii_case("Engine"))
                .take(MAX_TOP_DIRS);
            for item in tops {
                match env.list_dir(&dir.join(&item.name)) {
                    Ok(Some(sub)) => {
                        if sub
                            .iter()
                            .any(|s| s.is_dir && s.name.eq_ignore_ascii_case("Binaries"))
                        {
                            add(&mut e.tokens, item.name.clone());
                        }
                    }
                    Ok(None) => {}
                    Err(err) => misses.add(format!("{}: {err}", dir.join(&item.name).display())),
                }
            }
        }
    }
    if out.state == SourceState::Ok {
        out.state = misses.state();
    }
}

/// An app as a source read it, before its install locations are resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawEntry {
    pub source: AppSource,
    pub name: String,
    pub publisher: Option<String>,
    /// Folders as written (quotes and arguments already removed, `%VAR%` already expanded).
    pub dirs: Vec<String>,
    pub exe_names: Vec<String>,
    pub tokens: Vec<String>,
}

impl RawEntry {
    pub fn new(source: AppSource, name: impl Into<String>) -> Self {
        Self {
            source,
            name: name.into(),
            publisher: None,
            dirs: Vec::new(),
            exe_names: Vec::new(),
            tokens: Vec::new(),
        }
    }
}

/// What one source gives back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceOut {
    pub state: SourceState,
    pub entries: Vec<RawEntry>,
    /// Values dropped before resolving (a `%VAR%` that does not expand).
    pub dropped: u32,
}

impl SourceOut {
    pub fn absent() -> Self {
        Self {
            state: SourceState::Absent,
            entries: Vec::new(),
            dropped: 0,
        }
    }

    pub fn failed(why: impl Into<String>) -> Self {
        Self {
            state: SourceState::Failed(why.into()),
            entries: Vec::new(),
            dropped: 0,
        }
    }
}

/// Counts the parts of a source that could not be read, for a `Partial` reason.
#[derive(Debug, Default)]
pub struct Misses(Vec<String>);

impl Misses {
    pub fn add(&mut self, what: impl Into<String>) {
        self.0.push(what.into());
    }

    /// `Ok` when nothing was missed, else `Partial` naming the first miss and how many more.
    pub fn state(&self) -> SourceState {
        match self.0.as_slice() {
            [] => SourceState::Ok,
            [one] => SourceState::Partial(one.clone()),
            [first, rest @ ..] => SourceState::Partial(format!("{first} 외 {}건", rest.len())),
        }
    }
}

/// The program base name of a path or command line (`C:\x\Game.exe` → `Game`), when it ends
/// in `.exe`. Uninstallers and updaters say nothing about the app and are left out.
pub fn exe_base(path: &str) -> Option<String> {
    let file = path.rsplit(['\\', '/']).next()?;
    let stem = file.get(..file.len().checked_sub(4)?)?;
    if !file.get(file.len() - 4..)?.eq_ignore_ascii_case(".exe") || stem.is_empty() {
        return None;
    }
    let lower = stem.to_lowercase();
    let generic = ["unins", "uninst", "setup", "update", "msiexec", "install"];
    (!generic.iter().any(|g| lower.starts_with(g))).then(|| stem.to_string())
}

/// A launcher's own program (`steam.exe`, `upc.exe`): a game it installed points its uninstall
/// command there, so the name and folder are the launcher's, not the game's.
pub fn is_launcher(exe_base: &str) -> bool {
    const LAUNCHERS: &[&str] = &[
        "steam",
        "upc",
        "uplay",
        "ubisoftconnect",
        "eadesktop",
        "origin",
        "epicgameslauncher",
        "battle.net",
        "battle.net launcher",
        "galaxyclient",
        "goggalaxy",
    ];
    LAUNCHERS.contains(&exe_base.to_lowercase().as_str())
}

/// The program path at the start of a command line: `"C:\x y\a.exe" /S` or `C:\x y\a.exe /S`
/// or `C:\x\a.exe,0` (an icon index). `None` when there is no `.exe` in it.
pub fn command_program(cmd: &str) -> Option<String> {
    let cmd = cmd.trim();
    if let Some(rest) = cmd.strip_prefix('"') {
        let end = rest.find('"')?;
        return Some(rest[..end].to_string());
    }
    let lower = cmd.to_lowercase();
    let end = lower.find(".exe")? + 4;
    cmd.get(..end).map(str::to_string)
}

/// The folder holding a program path (`C:\x\a.exe` → `C:\x`).
pub fn parent_dir(program: &str) -> Option<String> {
    let (dir, _) = program.rsplit_once('\\')?;
    (!dir.is_empty()).then(|| dir.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apps_command_lines_give_their_program_and_folder() {
        let cases = [
            (
                r#""C:\Program Files\X\unins000.exe" /SILENT"#,
                Some(r"C:\Program Files\X\unins000.exe"),
            ),
            (
                r"C:\Program Files\X\uninstall.exe /S",
                Some(r"C:\Program Files\X\uninstall.exe"),
            ),
            (r"C:\Games\X\x.EXE,0", Some(r"C:\Games\X\x.EXE")),
            (
                r#""C:\Users\me\AppData\Local\Discord\Update.exe" --uninstall"#,
                Some(r"C:\Users\me\AppData\Local\Discord\Update.exe"),
            ),
            (r"MsiExec.exe /X{1234}", Some("MsiExec.exe")),
            (r"C:\x\icon.ico", None),
            ("\"unterminated", None),
        ];
        for (cmd, want) in cases {
            assert_eq!(command_program(cmd).as_deref(), want, "{cmd}");
        }
        assert_eq!(
            parent_dir(r"C:\Games\X\x.exe").as_deref(),
            Some(r"C:\Games\X")
        );
        assert_eq!(parent_dir("MsiExec.exe"), None);
        assert_eq!(exe_base(r"C:\Games\X\Game.exe").as_deref(), Some("Game"));
        assert_eq!(exe_base(r"C:\Games\X\unins000.exe"), None);
        assert_eq!(exe_base(r"C:\Games\X\Update.exe"), None);
        assert_eq!(exe_base(r"C:\Games\X\a.dll"), None);
        assert_eq!(exe_base(".exe"), None);
        assert_eq!(exe_base("한.exe").as_deref(), Some("한"));
    }

    #[test]
    fn apps_misses_name_the_first_and_count_the_rest() {
        let mut m = Misses::default();
        assert_eq!(m.state(), SourceState::Ok);
        m.add("a");
        assert_eq!(m.state(), SourceState::Partial("a".into()));
        m.add("b");
        m.add("c");
        assert_eq!(m.state(), SourceState::Partial("a 외 2건".into()));
    }
}
