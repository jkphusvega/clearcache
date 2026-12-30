//! Restore (M4 design 4, S12, Q2): an entry goes back to its original place, beside what is
//! there now, or to a folder the user picks in a Windows dialog. Given the record id, never a
//! scan generation (eng review D4: ids are never reused, and the state is checked).
//!
//! ```text
//! gate:  token ─ records ─ quarantine folder ─ entry is held ─ (pick a folder) ─ job flag
//! item:  open the item in its item folder (no link, same kind, same file ID)
//! where: TestZone ─ not in the quarantine root ─ fresh protection context: not protected,
//!        no sync root (detected again), nothing unresolved ─ parent exists, held as a chain
//!        (no link) ─ same volume ─ the name is free (else Conflict, or the next
//!        "이름 (restored N)" when asked or in a picked folder)
//! move:  restoring (with the target) ─ rename by handle ─ arrived (file ID) ─ restored,
//!        empty item folder and manifest removed, logged
//! ```
//!
//! "기존 것 유지하고 격리본 완전 삭제" is a purge of the entry (T6), not a restore. The scan
//! result is left as it is: a new scan shows the restored item.

use serde::{Deserialize, Serialize};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::fsops::{self, Access, FsError, Handle};
use super::guard::{self, DiskWrite, UserFolder};
use super::store::{self, Action, Entry, LogEntry, Outcome, Status, Store};
use super::{Env, Flow, Point};
use crate::core::protect::CanonPath;
use crate::core::scan::syncroots;
use crate::core::session::ScanSession;

/// `restore_item(entry_id, how)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum How {
    /// Its original place under its own name; `Conflict` if the name is taken.
    Original,
    /// Its original place under the first free "이름 (restored)", "이름 (restored 2)", …
    SideBySide,
    /// A folder the user picks (Q2). A taken name restores side by side there: the user chose
    /// a new place, and nothing is ever replaced.
    PickLocation,
}

/// Picks the folder for `How::PickLocation`; `None` when the user cancels. Tests inject one.
pub trait FolderPicker {
    fn pick(&self) -> Result<Option<PathBuf>, String>;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Restored {
    pub entry_id: i64,
    /// Where it is now; shown in the result line only, never sent back as an input.
    pub path: PathBuf,
    /// It went in under another name ("이름 (restored N)").
    pub renamed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum RestoreError {
    /// The gate: elevated, another job or a scan, the records or the quarantine folder.
    Refused {
        why: String,
    },
    NotFound,
    /// Not `held` (already restored, purged, missing, an orphan without an original place).
    NotHeld {
        status: Status,
    },
    /// The item in its item folder is not the one recorded.
    ItemChanged {
        what: String,
    },
    /// The destination cannot take it (S12, S10); the screen offers "다른 위치에 복원" when
    /// `offer_pick`.
    Destination {
        why: String,
        offer_pick: bool,
    },
    /// The name is taken at the original place: the screen asks (SPEC "복원 충돌").
    Conflict {
        name: String,
    },
    /// The folder dialog was closed.
    Cancelled,
    InUse {
        code: String,
    },
    Failed {
        error: String,
    },
}

impl std::fmt::Display for RestoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RestoreError::Refused { why } => f.write_str(why),
            RestoreError::NotFound => f.write_str("격리 기록이 없습니다"),
            RestoreError::NotHeld { status } => {
                write!(f, "보관 중이 아닌 항목입니다({})", status.as_str())
            }
            RestoreError::ItemChanged { what } => write!(f, "격리함의 항목이 바뀜: {what}"),
            RestoreError::Destination { why, .. } => write!(f, "그 위치에 복원할 수 없음: {why}"),
            RestoreError::Conflict { name } => write!(f, "같은 이름이 이미 있음: {name}"),
            RestoreError::Cancelled => f.write_str("취소됨"),
            RestoreError::InUse { code } => write!(f, "사용 중 ({code})"),
            RestoreError::Failed { error } => write!(f, "복원하지 못함: {error}"),
        }
    }
}

fn refused(why: impl ToString) -> RestoreError {
    RestoreError::Refused {
        why: why.to_string(),
    }
}

fn failed(e: impl ToString) -> RestoreError {
    RestoreError::Failed {
        error: e.to_string(),
    }
}

/// Restores entry `entry_id`. Every refusal but a closed dialog is logged.
pub fn restore(
    session: &Arc<ScanSession>,
    env: &Env,
    entry_id: i64,
    how: How,
    picker: &dyn FolderPicker,
) -> Result<Restored, RestoreError> {
    let w = guard::begin().map_err(refused)?;
    let store = Store::open(&env.db).map_err(refused)?.store;
    let out = run(session, env, &w, &store, entry_id, how, picker);
    // Back where the scan saw it, under its own name: its row can be checked again.
    if matches!(&out, Ok(r) if how == How::Original && !r.renamed) {
        crate::core::selection::restored(session, entry_id);
    }
    if let Err(e) = &out {
        if *e != RestoreError::Cancelled {
            let path = store
                .get(entry_id)
                .ok()
                .flatten()
                .map(|x| x.item.original_path)
                .unwrap_or_default();
            let _ = store.log(&LogEntry {
                action: Action::Refused,
                path,
                size_bytes: None,
                outcome: match e {
                    RestoreError::Failed { .. } => Outcome::Failed,
                    _ => Outcome::Refused,
                },
                error: Some(e.to_string()),
                detail: Some(format!("복원 #{entry_id}")),
            });
        }
    }
    out
}

fn run(
    session: &Arc<ScanSession>,
    env: &Env,
    w: &DiskWrite,
    store: &Store,
    entry_id: i64,
    how: How,
    picker: &dyn FolderPicker,
) -> Result<Restored, RestoreError> {
    let folder = guard::open_user_folder(w, &env.root).map_err(refused)?;
    held(store, entry_id)?;
    // The dialog is open before the job starts, so a scan is not refused meanwhile.
    let picked = match how {
        How::PickLocation => Some(
            picker
                .pick()
                .map_err(|e| failed(format!("폴더 선택 창: {e}")))?
                .ok_or(RestoreError::Cancelled)?,
        ),
        How::Original | How::SideBySide => None,
    };
    let _job = session.begin_job().map_err(refused)?;
    // Read again under the job flag: nothing else changes it now.
    let entry = held(store, entry_id)?;

    // The item, where the record says (step 2).
    let (day_dir, container) = open_container(&folder, &entry)?;
    let name = OsStr::new(&entry.item.item_name);
    let item = match fsops::open_in(&container, name, Access::Move) {
        Ok(h) => h,
        Err(FsError::NotFound) => return Err(item_changed("격리함에 없음")),
        Err(e) => return Err(fs_error(e)),
    };
    let info = fsops::info(&item).map_err(fs_error)?;
    if info.is_reparse() {
        return Err(item_changed("링크"));
    }
    if info.is_dir != entry.item.is_dir {
        return Err(item_changed("폴더·파일 종류"));
    }
    if info.id.to_hex() != entry.item.file_id {
        return Err(item_changed("다른 항목(파일 ID)"));
    }

    // Where it goes (steps 3-6).
    let offer_pick = how != How::PickLocation;
    let dest_err = |why: String| RestoreError::Destination { why, offer_pick };
    let parent = match &picked {
        Some(p) => p.clone(),
        None => Path::new(&entry.item.original_path)
            .parent()
            .map(Path::to_path_buf)
            .ok_or_else(|| dest_err("원래 위치를 알 수 없음".into()))?,
    };
    check_place(env, &parent.join(name)).map_err(dest_err)?;
    let chain = match fsops::hold_chain(&parent) {
        Ok(c) => c,
        Err(FsError::NotFound) => return Err(dest_err("상위 폴더가 없습니다".into())),
        Err(FsError::Reparse(p)) => {
            return Err(dest_err(format!("링크가 있는 경로: {}", p.display())))
        }
        Err(e) => return Err(dest_err(e.to_string())),
    };
    let volume = fsops::info(chain.dir()).map_err(fs_error)?.id.volume;
    if !(env.same_volume)(volume, info.id.volume) {
        return Err(dest_err("격리함과 다른 드라이브".into()));
    }
    let side = how == How::SideBySide || picked.is_some();
    let dest_name = free_name(chain.dir(), &entry.item.item_name, entry.item.is_dir, side)?;
    let dest = parent.join(&dest_name);
    if dest_name != entry.item.item_name {
        // The new name is a new path: the same checks.
        check_place(env, &dest).map_err(dest_err)?;
    }
    let dest_text = dest
        .to_str()
        .ok_or_else(|| dest_err("기록할 수 없는 경로".into()))?
        .to_string();

    // Recorded first, then moved (step 7).
    store.begin_restore(entry_id, &dest_text).map_err(refused)?;
    let back_to_held = |why: RestoreError| -> RestoreError {
        if store
            .transition(entry_id, &[Status::Restoring], Status::Held, None, None)
            .is_err()
        {
            let _ = store::reconcile(store, w, &folder);
        }
        why
    };
    if hook(env, Point::BeforeRename, &dest) == Flow::Crash {
        return Err(failed("시험: 멈춤"));
    }
    if let Err(e) = fsops::rename_into(w, &item, chain.dir(), OsStr::new(&dest_name)) {
        return Err(back_to_held(match e {
            FsError::NameCollision => RestoreError::Conflict { name: dest_name },
            e => fs_error(e),
        }));
    }
    match hook(env, Point::AfterRename, &dest) {
        Flow::Crash => return Err(failed("시험: 멈춤")),
        #[cfg(test)]
        Flow::FailStore => store.fail_transitions.set(1),
        _ => {}
    }
    let arrived = fsops::open_in(chain.dir(), OsStr::new(&dest_name), Access::Look)
        .and_then(|h| fsops::info(&h))
        .map(|i| i.id);
    if arrived != Ok(info.id) {
        return Err(match fsops::rename_into(w, &item, &container, name) {
            Ok(()) => back_to_held(failed("도착 확인 실패")),
            // Left `restoring`: reconcile finds it wherever it is.
            Err(e) => failed(format!("도착을 확인하지 못했고 되돌리지도 못함: {e}")),
        });
    }
    drop(item);
    drop(container);
    drop(chain);
    if store
        .transition(entry_id, &[Status::Restoring], Status::Restored, None, None)
        .is_err()
    {
        // A6: the move happened; reconcile sees it at the target and records it.
        let _ = store::reconcile(store, w, &folder);
    } else {
        let _ = store::remove_container(w, &day_dir, entry_id);
    }
    let _ = store.log(&LogEntry {
        action: Action::Restore,
        path: dest_text,
        size_bytes: Some(entry.item.size_logical),
        outcome: Outcome::Ok,
        error: None,
        detail: Some(format!("#{entry_id} ← {}", entry.item.original_path)),
    });
    Ok(Restored {
        entry_id,
        path: dest,
        renamed: dest_name != entry.item.item_name,
    })
}

fn hook(env: &Env, at: Point, path: &Path) -> Flow {
    env.hook.as_ref().map_or(Flow::Go, |h| h(at, path))
}

fn item_changed(what: &str) -> RestoreError {
    RestoreError::ItemChanged {
        what: what.to_string(),
    }
}

fn fs_error(e: FsError) -> RestoreError {
    match e {
        FsError::InUse(code) => RestoreError::InUse { code },
        e => failed(e),
    }
}

fn held(store: &Store, id: i64) -> Result<Entry, RestoreError> {
    let e = store
        .get(id)
        .map_err(refused)?
        .ok_or(RestoreError::NotFound)?;
    match e.status {
        Status::Held => Ok(e),
        status => Err(RestoreError::NotHeld { status }),
    }
}

/// The day folder and the item folder, held.
fn open_container(folder: &UserFolder, e: &Entry) -> Result<(Handle, Handle), RestoreError> {
    let missing = |_| item_changed("항목 폴더가 없음");
    if !guard::is_day(&e.item.day) {
        return Err(item_changed("날짜 폴더 이름이 아님"));
    }
    let day = fsops::hold_dir_in(folder.dir(), OsStr::new(&e.item.day)).map_err(missing)?;
    let container = fsops::hold_dir_in(&day, &e.folder_name()).map_err(missing)?;
    Ok((day, container))
}

/// S12 on the place an item is about to take, with a context built now (sync roots detected
/// again): the TestZone in debug builds, not in the quarantine root, not protected, no sync
/// root around it (by settings or by a marker), nothing unresolved over it.
fn check_place(env: &Env, dest: &Path) -> Result<(), String> {
    guard::check_testzone(dest)?;
    let canon = CanonPath::new(dest).ok_or("경로를 확인할 수 없음")?;
    if CanonPath::new(&env.root).is_some_and(|root| canon.starts_with(&root)) {
        return Err("격리함 안".into());
    }
    let ctx = (env.protect)();
    if let Some(p) = ctx.path_protections(dest).primary() {
        return Err(format!("보호 대상 ({p:?})"));
    }
    if ctx.sync_unverified(&canon) {
        return Err("동기화 폴더인지 확인하지 못함".into());
    }
    if let Some(u) = ctx.unresolved_for(&canon) {
        return Err(format!("보호 위치를 확인하지 못함: {}", u.what));
    }
    match syncroots::marked_ancestor(dest) {
        Ok(None) => Ok(()),
        Ok(Some(root)) => Err(format!("동기화 폴더 안: {}", root.display())),
        Err((anc, e)) => Err(format!("동기화 표식 확인 실패: {} ({e})", anc.display())),
    }
}

/// `name` when it is free in `dir`; otherwise `Conflict`, or with `side` the first free
/// "이름 (restored)", "이름 (restored 2)", … (a file keeps its extension last).
fn free_name(dir: &Handle, name: &str, is_dir: bool, side: bool) -> Result<String, RestoreError> {
    let taken = |n: &str| match fsops::open_in(dir, OsStr::new(n), Access::Look) {
        Ok(_) => Ok(true),
        Err(FsError::NotFound) => Ok(false),
        Err(e) => Err(fs_error(e)),
    };
    if !taken(name)? {
        return Ok(name.to_string());
    }
    if !side {
        return Err(RestoreError::Conflict {
            name: name.to_string(),
        });
    }
    for n in 1..=999 {
        let candidate = restored_name(name, is_dir, n);
        if !taken(&candidate)? {
            return Ok(candidate);
        }
    }
    Err(failed("나란히 둘 이름이 남지 않음"))
}

pub fn restored_name(name: &str, is_dir: bool, n: u32) -> String {
    let tag = if n == 1 {
        " (restored)".to_string()
    } else {
        format!(" (restored {n})")
    };
    match name.rsplit_once('.') {
        Some((stem, ext)) if !is_dir && !stem.is_empty() && !ext.is_empty() => {
            format!("{stem}{tag}.{ext}")
        }
        _ => format!("{name}{tag}"),
    }
}

// ----- the Windows folder dialog -----

/// `IFileOpenDialog` in folder mode (Q2), on a thread of its own initialised as a
/// single-threaded apartment, owned by the app window (eng review A7).
pub struct DialogPicker {
    /// The app window (`HWND` as an integer), so the dialog stays in front of it.
    pub owner: Option<isize>,
}

impl FolderPicker for DialogPicker {
    fn pick(&self) -> Result<Option<PathBuf>, String> {
        let owner = self.owner;
        std::thread::spawn(move || dialog::pick_folder(owner))
            .join()
            .map_err(|_| "폴더 선택 창 스레드가 멈춤".to_string())?
    }
}

mod dialog {
    use std::path::PathBuf;
    use windows::core::HSTRING;
    use windows::Win32::Foundation::{ERROR_CANCELLED, HWND};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::{
        FileOpenDialog, IFileOpenDialog, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
    };

    pub fn pick_folder(owner: Option<isize>) -> Result<Option<PathBuf>, String> {
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
            .ok()
            .map_err(|e| e.message())?;
        let out = unsafe { show(owner) };
        unsafe { CoUninitialize() };
        out.map_err(|e| e.message())
    }

    unsafe fn show(owner: Option<isize>) -> windows::core::Result<Option<PathBuf>> {
        let dlg: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        dlg.SetOptions(dlg.GetOptions()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)?;
        dlg.SetTitle(&HSTRING::from("복원할 위치 고르기"))?;
        let parent = owner.map(|h| HWND(h as *mut _));
        if let Err(e) = dlg.Show(parent) {
            if e.code() == ERROR_CANCELLED.to_hresult() {
                return Ok(None);
            }
            return Err(e);
        }
        let item = dlg.GetResult()?;
        let text = item.GetDisplayName(SIGDN_FILESYSPATH)?;
        let path = text.to_string();
        CoTaskMemFree(Some(text.0 as *const _));
        Ok(Some(PathBuf::from(path.map_err(|_| {
            windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL)
        })?)))
    }
}

#[cfg(test)]
#[path = "restore_tests.rs"]
mod tests;
