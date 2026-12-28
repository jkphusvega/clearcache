//! Phase 2: `exclusive_bytes` — how much disk space removing a folder would actually free.
//!
//! Rule: the scope is one or more roots and everything below them. A file's on-disk size counts
//! toward `exclusive_bytes` once, and only if the number of its links seen inside the scope
//! equals its `nNumberOfLinks`; otherwise it counts toward `shared_bytes` (a link lives outside).
//!
//! Flow (M2 runs it after the walk result is on screen, D13; M3b runs it per selected row):
//! ```text
//! each root ─► gone?        ── yes ─► skipped, scan-time bytes unverified (D23); all gone ─► failed
//!          └─► unreadable?  ── yes ─► failed (D16)
//! enumerate files (listing only); a subfolder that cannot be read ─► failed (D16, `Fail`)
//!   cloud attribute?  ── yes ─► never opened, 0 bytes
//!   inside sync root? ── yes ─► never opened, logical size, unverified (Q3)
//!   CreateFileW(FILE_READ_ATTRIBUTES, share all, OPEN_REPARSE_POINT|BACKUP_SEMANTICS)
//!     ├ fails ─► logical size, unverified (Q3)
//!     └ same handle: file id + link count + EndOfFile/AllocationSize/compressed size (D11)
//!   links in scope == nNumberOfLinks ? exclusive : shared (and kept for the selection total, D18)
//! scan-time bytes − listed bytes, if positive ─► unverified (D16: deleted since the scan)
//! ```
//! Cloud and sync-root checks happen before the opener is called; the opener is a trait so
//! tests can prove it is never called for those files.

use rayon::prelude::*;
use serde::Serialize;
use std::collections::HashMap;
use std::fs;
use std::io;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};

use crate::core::paths;
use crate::core::scan::attrs::{self, EntryKind};
use crate::core::scan::progress::Progress;
use crate::core::scan::syncroots::SyncRootDetection;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FileKey {
    pub volume: u32,
    pub index: u64,
}

#[derive(Debug, Clone, Copy)]
pub struct FileInfo {
    pub key: FileKey,
    pub links: u32,
    pub end_of_file: u64,
    pub disk_bytes: u64,
}

pub trait FileOpener: Sync {
    /// Opens with the fixed flags above and reads everything from that one handle.
    fn open_info(&self, path: &Path) -> Result<FileInfo, String>;
}

/// Why a scope has no result (D16). The row is not selected; pressing it again retries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Failure {
    /// The root is gone or cannot be read; for several roots, all of them are gone.
    /// "확보량 계산 실패: 폴더가 사라졌거나 읽을 수 없음".
    RootUnreadable,
    /// A folder below a root (or one of several roots) exists but cannot be read, so what is
    /// inside is unknown. "하위 폴더를 읽지 못해 안전 확인 불가" (user 2026-11-12).
    SubfolderUnreadable,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct AccountingUpdate {
    pub node_id: u32,
    pub exclusive_bytes: u64,
    pub shared_bytes: u64,
    pub unverified_files: u32,
    /// Bytes that could not be confirmed (Q3): files never opened (sync root) or that failed
    /// to open, plus scan-time bytes no longer listed (D16) and roots gone since the scan (D23).
    /// Never part of `exclusive_bytes`; shown as a maximum.
    pub unverified_bytes: u64,
    /// Handle-based size (EndOfFile); a hard-linked file's listing size can be stale (D11).
    pub logical_bytes: u64,
    /// Roots gone since the scan (Temp members, D23); their bytes are in `unverified_bytes`.
    pub vanished_roots: u32,
    /// Set when the scope failed; every other field is then 0.
    pub failure: Option<Failure>,
}

impl AccountingUpdate {
    fn failed(node_id: u32, f: Failure) -> Self {
        AccountingUpdate {
            node_id,
            exclusive_bytes: 0,
            shared_bytes: 0,
            unverified_files: 0,
            unverified_bytes: 0,
            logical_bytes: 0,
            vanished_roots: 0,
            failure: Some(f),
        }
    }
}

/// One path the scope covers, with its size at scan time (`tree_bytes`).
#[derive(Debug, Clone)]
pub struct Root {
    pub path: PathBuf,
    pub scan_bytes: u64,
}

/// A result-tree node below the roots that gets its own update (M2: nested allow-listed folders).
#[derive(Debug, Clone)]
pub struct ScopeNode {
    pub id: u32,
    pub path: PathBuf,
    pub scan_bytes: u64,
}

/// What to do with a folder below a root that cannot be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnUnreadable {
    /// Fail the scope (selection, D16): its contents are unknown, and `check_item` would refuse it.
    Fail,
    /// Leave it out (M2 allow list): a folder already unreadable during the scan is counted in
    /// `skipped_descendants`, and one readable then is caught by the scan-bytes remainder.
    Skip,
}

/// One allow-listed subtree (M2) or one selected row (M3b). A Temp virtual row has one root per
/// member (D23); the union total recount has one per selected row's root (D18, D21).
#[derive(Debug, Clone)]
pub struct Scope {
    /// The row the totals are for; every file in the scope counts toward it.
    pub node_id: u32,
    pub roots: Vec<Root>,
    pub nodes: Vec<ScopeNode>,
    pub unreadable: OnUnreadable,
}

impl Scope {
    pub fn folder(node_id: u32, path: PathBuf, scan_bytes: u64, unreadable: OnUnreadable) -> Self {
        Scope {
            node_id,
            roots: vec![Root { path, scan_bytes }],
            nodes: Vec::new(),
            unreadable,
        }
    }

    fn node_ids(&self) -> impl Iterator<Item = u32> + '_ {
        std::iter::once(self.node_id).chain(self.nodes.iter().map(|n| n.id))
    }
}

/// A file with a link outside the scope (D18): kept so the selection total can tell whether
/// the selected rows together hold all its links, without reading the disk again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SharedFile {
    /// Links seen inside the scope.
    pub seen: u32,
    pub links: u32,
    pub disk_bytes: u64,
}

#[derive(Debug, Clone)]
pub struct ScopeResult {
    /// The update of `Scope::node_id`.
    pub total: AccountingUpdate,
    /// Updates of the nested nodes (`Scope::nodes`), by node id.
    pub nested: Vec<AccountingUpdate>,
    pub shared_files: HashMap<FileKey, SharedFile>,
}

/// Over this many kept keys (all selected rows together) the selection total recounts the union
/// on disk instead (D18, D21). About 170 MiB of kept lists at the cap (measured: ~88 B a key,
/// T13); the recount itself peaks higher (~400 B a file in the union, freed when it ends).
pub const SHARED_KEYS_CAP: usize = 2_000_000;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UnionTotal {
    pub exclusive_bytes: u64,
    pub unverified_bytes: u64,
}

/// The selection total from kept results (D18, R2-3): each row's `exclusive_bytes`, plus once
/// the size of every file whose links the rows hold together. Rows never overlap (a parent and
/// its child are never both selected), so this equals accounting one scope with all their
/// roots (tested). For display only: M4 decides by its own check right before quarantine.
pub fn union_total(rows: &[&ScopeResult]) -> UnionTotal {
    let mut t = UnionTotal::default();
    let mut seen: HashMap<FileKey, (u32, SharedFile)> = HashMap::new();
    for r in rows {
        t.exclusive_bytes += r.total.exclusive_bytes;
        t.unverified_bytes += r.total.unverified_bytes;
        for (k, f) in &r.shared_files {
            seen.entry(*k).or_insert((0, *f)).0 += f.seen;
        }
    }
    for (count, f) in seen.values() {
        if *count >= f.links {
            t.exclusive_bytes += f.disk_bytes;
        }
    }
    t
}

struct FileRec {
    path: PathBuf,
    root: usize,
    chain: Vec<u32>,
    attrs: u32,
    size: u64,
}

enum Outcome {
    Skip,
    Unverified(u64),
    Info(FileInfo),
}

pub const CANCEL_CHECK_EVERY: usize = 1000;

/// M2: every scope in turn. A failed scope sends a failed update for each of its nodes.
/// Returns `false` if cancelled (updates already sent for finished scopes stay valid).
pub fn run(
    scopes: &[Scope],
    opener: &dyn FileOpener,
    sync: &SyncRootDetection,
    max_depth: usize,
    progress: &Progress,
    on_update: &mut (dyn FnMut(AccountingUpdate) + Send),
) -> bool {
    for scope in scopes {
        if progress.is_cancelled() {
            return false;
        }
        match account(scope, opener, sync, max_depth, progress) {
            Some(Ok(r)) => std::iter::once(r.total)
                .chain(r.nested)
                .for_each(&mut *on_update),
            Some(Err(f)) => scope
                .node_ids()
                .for_each(|id| on_update(AccountingUpdate::failed(id, f))),
            None => return false,
        }
    }
    !progress.is_cancelled()
}

/// Gone rather than unreadable: deleted (or its parent deleted) since the scan.
fn is_gone(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::NotFound || matches!(e.raw_os_error(), Some(2 | 3))
}

/// One scope. `None` = cancelled.
pub fn account(
    scope: &Scope,
    opener: &dyn FileOpener,
    sync: &SyncRootDetection,
    max_depth: usize,
    progress: &Progress,
) -> Option<Result<ScopeResult, Failure>> {
    let by_path: HashMap<String, u32> = scope
        .nodes
        .iter()
        .filter(|n| n.id != scope.node_id)
        .map(|n| (paths::norm(&n.path), n.id))
        .collect();
    let mut files: Vec<FileRec> = Vec::new();
    let (mut vanished, mut unreadable) = (0u32, 0u32);
    for (i, root) in scope.roots.iter().enumerate() {
        let mut chain = vec![scope.node_id];
        chain.extend(by_path.get(&paths::norm(&root.path)));
        let meta = match fs::symlink_metadata(paths::verbatim(&root.path)) {
            Ok(m) => m,
            Err(e) if is_gone(&e) => {
                vanished += 1;
                continue;
            }
            Err(_) => {
                unreadable += 1;
                continue;
            }
        };
        match attrs::classify(meta.file_attributes(), meta.file_type().is_symlink()) {
            EntryKind::Link => {}
            EntryKind::File | EntryKind::CloudOnly => files.push(FileRec {
                path: root.path.clone(),
                root: i,
                chain,
                attrs: meta.file_attributes(),
                size: meta.len(),
            }),
            EntryKind::Dir => {
                let walk = Enumerate {
                    root: i,
                    by_path: &by_path,
                    max_depth,
                    unreadable: scope.unreadable,
                    progress,
                };
                match walk.dir(&root.path, chain, 0) {
                    Ok(v) => files.extend(v),
                    Err(Unread::Root(e)) if is_gone(&e) => {
                        vanished += 1;
                    }
                    Err(Unread::Root(_)) => unreadable += 1,
                    Err(Unread::Below) => return Some(Err(Failure::SubfolderUnreadable)),
                }
            }
        }
        if progress.is_cancelled() {
            return None;
        }
    }
    if vanished + unreadable == scope.roots.len() as u32 {
        return Some(Err(Failure::RootUnreadable));
    }
    if unreadable > 0 {
        return Some(Err(Failure::SubfolderUnreadable));
    }

    let outcomes: Vec<Outcome> = files
        .par_chunks(CANCEL_CHECK_EVERY)
        .map(|chunk| {
            if progress.is_cancelled() {
                return Vec::new();
            }
            let out: Vec<Outcome> = chunk
                .iter()
                .map(|f| classify_file(f, opener, sync))
                .collect();
            progress.add(chunk.len() as u64, 0);
            out
        })
        .flatten()
        .collect();
    if progress.is_cancelled() {
        return None;
    }

    #[derive(Default, Clone, Copy)]
    struct Acc {
        excl: u64,
        shared: u64,
        unverified: u32,
        unverified_bytes: u64,
        logical: u64,
        /// Listing sizes, counted like the walk (cloud-only files left out).
        listed: u64,
    }
    let mut acc: HashMap<u32, Acc> = scope.node_ids().map(|id| (id, Acc::default())).collect();
    let mut listed_by_root = vec![0u64; scope.roots.len()];
    let mut multi: HashMap<FileKey, (FileInfo, Vec<&[u32]>)> = HashMap::new();

    for (f, o) in files.iter().zip(&outcomes) {
        if !attrs::is_cloud_only(f.attrs) {
            listed_by_root[f.root] += f.size;
            for id in &f.chain {
                acc.entry(*id).or_default().listed += f.size;
            }
        }
        match o {
            Outcome::Skip => {}
            Outcome::Unverified(size) => {
                for id in &f.chain {
                    let a = acc.entry(*id).or_default();
                    a.unverified_bytes += size;
                    a.logical += size;
                    a.unverified += 1;
                }
            }
            Outcome::Info(info) => {
                for id in &f.chain {
                    acc.entry(*id).or_default().logical += info.end_of_file;
                }
                if info.links <= 1 {
                    for id in &f.chain {
                        acc.entry(*id).or_default().excl += info.disk_bytes;
                    }
                } else {
                    multi
                        .entry(info.key)
                        .or_insert_with(|| (*info, Vec::new()))
                        .1
                        .push(&f.chain);
                }
            }
        }
    }

    let mut shared_files = HashMap::new();
    for (key, (info, chains)) in &multi {
        let mut seen: HashMap<u32, u32> = HashMap::new();
        for chain in chains {
            for id in chain.iter() {
                *seen.entry(*id).or_default() += 1;
            }
        }
        for (id, count) in seen {
            let a = acc.entry(id).or_default();
            if count >= info.links {
                a.excl += info.disk_bytes;
            } else {
                a.shared += info.disk_bytes;
                if id == scope.node_id {
                    shared_files.insert(
                        *key,
                        SharedFile {
                            seen: count,
                            links: info.links,
                            disk_bytes: info.disk_bytes,
                        },
                    );
                }
            }
        }
    }

    // D16: bytes the scan measured that are no longer listed (deleted since). Per root, so the
    // union recount of several rows adds up the same as the rows themselves (D18).
    let remainder: u64 = scope
        .roots
        .iter()
        .zip(&listed_by_root)
        .map(|(r, listed)| r.scan_bytes.saturating_sub(*listed))
        .sum();
    let update = |id: u32, remainder: u64, vanished_roots: u32| {
        let a = acc.get(&id).copied().unwrap_or_default();
        AccountingUpdate {
            node_id: id,
            exclusive_bytes: a.excl,
            shared_bytes: a.shared,
            unverified_files: a.unverified,
            unverified_bytes: a.unverified_bytes + remainder,
            logical_bytes: a.logical,
            vanished_roots,
            failure: None,
        }
    };
    let total = update(scope.node_id, remainder, vanished);
    let mut nested: Vec<AccountingUpdate> = scope
        .nodes
        .iter()
        .filter(|n| n.id != scope.node_id)
        .map(|n| {
            let listed = acc.get(&n.id).map_or(0, |a| a.listed);
            update(n.id, n.scan_bytes.saturating_sub(listed), 0)
        })
        .collect();
    nested.sort_by_key(|u| u.node_id);
    Some(Ok(ScopeResult {
        total,
        nested,
        shared_files,
    }))
}

fn classify_file(f: &FileRec, opener: &dyn FileOpener, sync: &SyncRootDetection) -> Outcome {
    // Both checks come before any call that could open the file.
    if attrs::is_cloud_only(f.attrs) {
        return Outcome::Skip;
    }
    if sync.contains(&f.path) {
        return Outcome::Unverified(f.size);
    }
    match opener.open_info(&f.path) {
        Ok(info) => Outcome::Info(info),
        Err(_) => Outcome::Unverified(f.size),
    }
}

enum Unread {
    /// The root folder itself.
    Root(io::Error),
    /// A folder below it (or an entry in one whose attributes could not be read).
    Below,
}

/// Listing-only enumeration of the files under one root, each tagged with the chain of
/// result-tree nodes containing it.
struct Enumerate<'a> {
    root: usize,
    by_path: &'a HashMap<String, u32>,
    max_depth: usize,
    unreadable: OnUnreadable,
    progress: &'a Progress,
}

impl Enumerate<'_> {
    fn dir(&self, dir: &Path, chain: Vec<u32>, depth: usize) -> Result<Vec<FileRec>, Unread> {
        if self.progress.is_cancelled() {
            return Ok(Vec::new());
        }
        let below = || match self.unreadable {
            OnUnreadable::Fail => Err(Unread::Below),
            OnUnreadable::Skip => Ok(Vec::new()),
        };
        let read = match fs::read_dir(paths::verbatim(dir)) {
            Ok(r) => r,
            Err(e) if depth == 0 => return Err(Unread::Root(e)),
            Err(_) => return below(),
        };
        let mut files = Vec::new();
        let mut subdirs = Vec::new();
        for entry in read {
            // Same as the walk, which marks such a folder `Contains(Unreadable)`.
            let Some(meta) = entry.ok().and_then(|e| e.metadata().ok().map(|m| (e, m))) else {
                if self.unreadable == OnUnreadable::Fail {
                    return Err(Unread::Below);
                }
                continue;
            };
            let (entry, meta) = meta;
            match attrs::classify(meta.file_attributes(), meta.file_type().is_symlink()) {
                EntryKind::Link => {}
                EntryKind::Dir => {
                    // Past the depth limit the walk skipped it too (and blocked the row).
                    if depth < self.max_depth {
                        subdirs.push(dir.join(entry.file_name()));
                    }
                }
                EntryKind::File | EntryKind::CloudOnly => files.push(FileRec {
                    path: dir.join(entry.file_name()),
                    root: self.root,
                    chain: chain.clone(),
                    attrs: meta.file_attributes(),
                    size: meta.len(),
                }),
            }
        }
        self.progress.set_current(dir);
        let recurse = |p: PathBuf| {
            let mut c = chain.clone();
            if let Some(id) = self.by_path.get(&paths::norm(&p)) {
                c.push(*id);
            }
            self.dir(&p, c, depth + 1)
        };
        // Same stack rule as the walk: parallel only near the top.
        let nested: Vec<Vec<FileRec>> = if depth < crate::core::scan::walk::PARALLEL_DEPTH {
            subdirs
                .into_par_iter()
                .map(recurse)
                .collect::<Result<_, _>>()?
        } else {
            subdirs.into_iter().map(recurse).collect::<Result<_, _>>()?
        };
        files.extend(nested.into_iter().flatten());
        Ok(files)
    }
}

pub struct Win32Opener;

impl FileOpener for Win32Opener {
    fn open_info(&self, path: &Path) -> Result<FileInfo, String> {
        win::open_info(path)
    }
}

mod win {
    use super::{FileInfo, FileKey};
    use std::path::Path;
    use windows::core::HSTRING;
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FileCompressionInfo, FileStandardInfo, GetFileInformationByHandle,
        GetFileInformationByHandleEx, BY_HANDLE_FILE_INFORMATION, FILE_COMPRESSION_INFO,
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
        FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_STANDARD_INFO, OPEN_EXISTING,
    };

    struct Handle(HANDLE);
    impl Drop for Handle {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }

    pub fn open_info(path: &Path) -> Result<FileInfo, String> {
        let wide = HSTRING::from(crate::core::paths::verbatim(path).as_os_str());
        let h = unsafe {
            CreateFileW(
                &wide,
                FILE_READ_ATTRIBUTES.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS,
                None,
            )
        }
        .map_err(|e| e.message())?;
        let h = Handle(h);

        let mut bhfi = BY_HANDLE_FILE_INFORMATION::default();
        unsafe { GetFileInformationByHandle(h.0, &mut bhfi) }.map_err(|e| e.message())?;

        let mut std_info = FILE_STANDARD_INFO::default();
        unsafe {
            GetFileInformationByHandleEx(
                h.0,
                FileStandardInfo,
                (&mut std_info as *mut FILE_STANDARD_INFO).cast(),
                size_of::<FILE_STANDARD_INFO>() as u32,
            )
        }
        .map_err(|e| e.message())?;

        let mut comp = FILE_COMPRESSION_INFO::default();
        let compressed = unsafe {
            GetFileInformationByHandleEx(
                h.0,
                FileCompressionInfo,
                (&mut comp as *mut FILE_COMPRESSION_INFO).cast(),
                size_of::<FILE_COMPRESSION_INFO>() as u32,
            )
        }
        .ok()
        .filter(|_| comp.CompressionFormat.0 != 0)
        .map(|_| comp.CompressedFileSize.max(0) as u64);

        Ok(FileInfo {
            key: FileKey {
                volume: bhfi.dwVolumeSerialNumber,
                index: ((bhfi.nFileIndexHigh as u64) << 32) | bhfi.nFileIndexLow as u64,
            },
            links: bhfi.nNumberOfLinks,
            end_of_file: std_info.EndOfFile.max(0) as u64,
            disk_bytes: compressed.unwrap_or(std_info.AllocationSize.max(0) as u64),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::testzone::{deny_list, fixture, write_file};
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Mutex;

    /// `nodes[0]` is the scope's own row (the root); scan-time bytes 0 (no remainder).
    fn scope(root: &Path, nodes: &[(u32, &Path)]) -> Scope {
        Scope {
            node_id: nodes[0].0,
            roots: vec![Root {
                path: root.to_path_buf(),
                scan_bytes: 0,
            }],
            nodes: nodes[1..]
                .iter()
                .map(|(i, p)| ScopeNode {
                    id: *i,
                    path: p.to_path_buf(),
                    scan_bytes: 0,
                })
                .collect(),
            unreadable: OnUnreadable::Fail,
        }
    }

    fn run_collect(
        scopes: &[Scope],
        opener: &dyn FileOpener,
        sync: &SyncRootDetection,
    ) -> HashMap<u32, AccountingUpdate> {
        let progress = Progress::default();
        let mut out = HashMap::new();
        assert!(run(scopes, opener, sync, 512, &progress, &mut |u| {
            out.insert(u.node_id, u);
        }));
        out
    }

    #[test]
    fn accounting_hardlinks_all_inside_scope_count_once_as_exclusive() {
        let fx = fixture();
        let root = fx.path().join("cache");
        write_file(&root.join("a").join("blob"), 10_000);
        write_file(&root.join("solo"), 5_000);
        fs::hard_link(root.join("a").join("blob"), root.join("b_link")).unwrap();

        let r = run_collect(
            &[scope(&root, &[(1, &root)])],
            &Win32Opener,
            &SyncRootDetection::default(),
        );
        let u = &r[&1];
        assert_eq!(u.shared_bytes, 0);
        // 10 000 counted once (not twice), rounded up to clusters.
        assert!(
            u.exclusive_bytes >= 15_000 && u.exclusive_bytes < 30_000,
            "{u:?}"
        );
        assert_eq!(u.unverified_files, 0);
        assert_eq!(u.logical_bytes, 25_000); // logical counts every link, like the walk
    }

    #[test]
    fn accounting_hardlink_outside_scope_is_shared() {
        let fx = fixture();
        let root = fx.path().join("cache");
        let a = root.join("a");
        write_file(&a.join("blob"), 10_000);
        fs::hard_link(a.join("blob"), fx.path().join("outside_link")).unwrap();
        let b = root.join("b");
        write_file(&b.join("x"), 1);
        fs::hard_link(a.join("blob"), b.join("inner_link")).unwrap();

        // Nested result nodes: root (all its links but one are inside), a, b.
        let r = run_collect(
            &[scope(&root, &[(1, &root), (2, &a), (3, &b)])],
            &Win32Opener,
            &SyncRootDetection::default(),
        );
        // blob has 3 links: a/blob, b/inner_link (in scope), outside_link (not).
        assert!(r[&1].shared_bytes >= 10_000, "{:?}", r[&1]);
        assert!(
            r[&2].shared_bytes >= 10_000 && r[&2].exclusive_bytes == 0,
            "{:?}",
            r[&2]
        );
        assert!(r[&3].shared_bytes >= 10_000, "{:?}", r[&3]);
        // The blob's size is counted once per scope, not once per link.
        assert!(r[&1].shared_bytes < 20_000);
    }

    #[test]
    fn accounting_nested_scope_hardlink_exclusive_only_at_parent() {
        let fx = fixture();
        let root = fx.path().join("cache");
        let a = root.join("a");
        let b = root.join("b");
        write_file(&a.join("blob"), 10_000);
        fs::create_dir_all(&b).unwrap();
        fs::hard_link(a.join("blob"), b.join("blob2")).unwrap();
        let r = run_collect(
            &[scope(&root, &[(1, &root), (2, &a), (3, &b)])],
            &Win32Opener,
            &SyncRootDetection::default(),
        );
        assert!(
            r[&1].exclusive_bytes >= 10_000 && r[&1].shared_bytes == 0,
            "{:?}",
            r[&1]
        );
        assert!(
            r[&2].exclusive_bytes == 0 && r[&2].shared_bytes >= 10_000,
            "{:?}",
            r[&2]
        );
    }

    /// Records every path it is asked to open; returns fixed info.
    #[derive(Default)]
    struct Spy {
        calls: Mutex<Vec<PathBuf>>,
        fail_with: Option<&'static str>,
    }
    impl FileOpener for Spy {
        fn open_info(&self, path: &Path) -> Result<FileInfo, String> {
            self.calls.lock().unwrap().push(path.to_path_buf());
            if let Some(e) = self.fail_with {
                return Err(e.into());
            }
            static NEXT: AtomicU32 = AtomicU32::new(1);
            Ok(FileInfo {
                key: FileKey {
                    volume: 1,
                    index: NEXT.fetch_add(1, Ordering::Relaxed) as u64,
                },
                links: 1,
                end_of_file: 100,
                disk_bytes: 4096,
            })
        }
    }

    #[test]
    fn accounting_never_opens_cloud_files() {
        let fx = fixture();
        let root = fx.path().join("cache");
        write_file(&root.join("local.bin"), 100);
        let cloud = root.join("cloud.bin");
        write_file(&cloud, 100);
        // Mark the fixture file as a cloud placeholder (attribute only, via attrib +O = offline).
        let st = std::process::Command::new("attrib")
            .arg("+O")
            .arg(&cloud)
            .status()
            .unwrap();
        assert!(st.success());
        assert!(attrs::is_cloud_only(
            fs::metadata(&cloud).unwrap().file_attributes()
        ));

        let spy = Spy::default();
        run_collect(
            &[scope(&root, &[(1, &root)])],
            &spy,
            &SyncRootDetection::default(),
        );
        let calls = spy.calls.lock().unwrap();
        assert_eq!(calls.len(), 1, "{calls:?}");
        assert!(calls[0].ends_with("local.bin"));
        let _ = std::process::Command::new("attrib")
            .arg("-O")
            .arg(&cloud)
            .status();
    }

    #[test]
    fn accounting_never_opens_files_in_sync_root() {
        let fx = fixture();
        let root = fx.path().join("cache");
        let synced = root.join("synced");
        write_file(&synced.join("doc.txt"), 700);
        write_file(&root.join("local.bin"), 100);

        let spy = Spy::default();
        let sync = SyncRootDetection::with_roots(vec![synced.clone()]);
        let r = run_collect(&[scope(&root, &[(1, &root)])], &spy, &sync);
        let calls = spy.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert!(calls[0].ends_with("local.bin"));
        assert_eq!(r[&1].unverified_files, 1); // the sync-root file: logical, unverified
                                               // Q3: unverified bytes are kept apart from the confirmed ones.
        assert_eq!(r[&1].exclusive_bytes, 4096);
        assert_eq!(r[&1].unverified_bytes, 700);
    }

    #[test]
    fn accounting_open_failure_counts_logical_and_unverified() {
        for err in ["sharing violation", "access denied"] {
            let fx = fixture();
            let root = fx.path().join("cache");
            write_file(&root.join("locked.bin"), 1234);
            write_file(&root.join("other.bin"), 10);
            let spy = Spy {
                fail_with: Some(err),
                ..Default::default()
            };
            let r = run_collect(
                &[scope(&root, &[(1, &root)])],
                &spy,
                &SyncRootDetection::default(),
            );
            assert_eq!(r[&1].unverified_files, 2, "{err}");
            assert_eq!(r[&1].exclusive_bytes, 0);
            assert_eq!(r[&1].unverified_bytes, 1244);
            assert_eq!(r[&1].shared_bytes, 0);
        }
    }

    #[test]
    fn accounting_cancel_returns_false() {
        let fx = fixture();
        let root = fx.path().join("cache");
        write_file(&root.join("a"), 1);
        let progress = Progress::default();
        progress.cancel();
        let mut n = 0;
        assert!(!run(
            &[scope(&root, &[(1, &root)])],
            &Win32Opener,
            &SyncRootDetection::default(),
            512,
            &progress,
            &mut |_| n += 1
        ));
        assert_eq!(n, 0);
    }

    fn one_with(
        scope: &Scope,
        opener: &dyn FileOpener,
        sync: &SyncRootDetection,
    ) -> Result<ScopeResult, Failure> {
        account(scope, opener, sync, 512, &Progress::default()).expect("not cancelled")
    }

    fn one(scope: &Scope) -> Result<ScopeResult, Failure> {
        one_with(scope, &Win32Opener, &SyncRootDetection::default())
    }

    fn folder(id: u32, path: &Path, scan_bytes: u64) -> Scope {
        Scope::folder(id, path.to_path_buf(), scan_bytes, OnUnreadable::Fail)
    }

    fn multi(roots: &[(&Path, u64)]) -> Scope {
        Scope {
            node_id: 1,
            roots: roots
                .iter()
                .map(|(p, b)| Root {
                    path: p.to_path_buf(),
                    scan_bytes: *b,
                })
                .collect(),
            nodes: Vec::new(),
            unreadable: OnUnreadable::Fail,
        }
    }

    /// Listing sizes below `dir`, as the walk counts them.
    fn listed(dir: &Path) -> u64 {
        fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| {
                let m = e.metadata().unwrap();
                if m.is_dir() {
                    listed(&e.path())
                } else {
                    m.len()
                }
            })
            .sum()
    }

    /// R2-3: a file linked only between two selected rows is in neither row's exclusive bytes,
    /// but it is in the total of both.
    #[test]
    fn accounting_union_total_counts_files_linked_only_between_rows() {
        let fx = fixture();
        let a = fx.path().join("store");
        let b = fx.path().join("proj");
        write_file(&a.join("blob"), 10_000);
        write_file(&b.join("own"), 3_000);
        fs::hard_link(a.join("blob"), b.join("blob")).unwrap();

        let ra = one(&folder(1, &a, 0)).unwrap();
        let rb = one(&folder(2, &b, 0)).unwrap();
        assert_eq!(ra.total.exclusive_bytes, 0);
        let blob = ra.total.shared_bytes;
        assert!(blob >= 10_000, "{:?}", ra.total);
        assert_eq!(ra.shared_files.len(), 1);
        assert_eq!(rb.shared_files.len(), 1);
        assert_eq!(
            union_total(&[&rb]).exclusive_bytes,
            rb.total.exclusive_bytes
        );
        assert_eq!(
            union_total(&[&ra, &rb]).exclusive_bytes,
            rb.total.exclusive_bytes + blob
        );
    }

    /// D18: the total from kept results equals a recount of the union on disk, byte for byte,
    /// for 50 seeded random selections (never a parent with its child).
    #[test]
    fn accounting_kept_total_equals_disk_recount_for_random_selections() {
        let fx = fixture();
        let base = fx.path().join("items");
        let item: Vec<PathBuf> = (0..6).map(|i| base.join(format!("i{i}"))).collect();
        let sub = item[0].join("sub"); // item 6, a child of item 0
        for (i, p) in item.iter().enumerate() {
            write_file(&p.join("own.bin"), 1_000 * (i + 1));
        }
        write_file(&sub.join("own.bin"), 7_000);
        write_file(&item[0].join("two.bin"), 20_000);
        fs::hard_link(item[0].join("two.bin"), item[1].join("two.bin")).unwrap();
        write_file(&item[2].join("sub2.bin"), 30_000);
        fs::hard_link(item[2].join("sub2.bin"), sub.join("sub2.bin")).unwrap();
        write_file(&item[1].join("three.bin"), 40_000);
        fs::hard_link(item[1].join("three.bin"), item[3].join("three.bin")).unwrap();
        fs::hard_link(item[1].join("three.bin"), item[4].join("three.bin")).unwrap();
        write_file(&item[2].join("out.bin"), 50_000);
        fs::hard_link(item[2].join("out.bin"), item[5].join("out.bin")).unwrap();
        write_file(&fx.path().join("elsewhere").join("x"), 1);
        fs::hard_link(
            item[2].join("out.bin"),
            fx.path().join("elsewhere").join("out.bin"),
        )
        .unwrap();
        write_file(&item[3].join("inner.bin"), 60_000);
        fs::hard_link(item[3].join("inner.bin"), item[3].join("inner2.bin")).unwrap();
        write_file(&item[4].join("synced").join("doc.txt"), 700);

        let mut all = item.clone();
        all.push(sub.clone());
        // Item 5 lost 777 bytes since the scan (D16 remainder).
        let scan: Vec<u64> = all
            .iter()
            .enumerate()
            .map(|(i, p)| listed(p) + if i == 5 { 777 } else { 0 })
            .collect();
        let sync = SyncRootDetection::with_roots(vec![item[4].join("synced")]);
        let kept: Vec<ScopeResult> = all
            .iter()
            .enumerate()
            .map(|(i, p)| one_with(&folder(i as u32, p, scan[i]), &Win32Opener, &sync).unwrap())
            .collect();

        let mut seed: u64 = 0x5eed_c1ea_7cac_4e01;
        let mut next = || {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) as u32
        };
        let mut checked = 0;
        while checked < 50 {
            let mut pick: Vec<usize> = (0..all.len()).filter(|_| next() % 2 == 0).collect();
            if pick.contains(&0) {
                pick.retain(|i| *i != 6);
            }
            if pick.is_empty() {
                continue;
            }
            checked += 1;
            let rows: Vec<&ScopeResult> = pick.iter().map(|i| &kept[*i]).collect();
            let from_kept = union_total(&rows);
            let roots: Vec<(&Path, u64)> =
                pick.iter().map(|i| (all[*i].as_path(), scan[*i])).collect();
            let disk = one_with(&multi(&roots), &Win32Opener, &sync).unwrap().total;
            assert_eq!(
                (from_kept.exclusive_bytes, from_kept.unverified_bytes),
                (disk.exclusive_bytes, disk.unverified_bytes),
                "seed state {seed:#x}, selection {pick:?}"
            );
        }
        // The three-link file with a link outside every item is never confirmed.
        let every: Vec<&ScopeResult> = (0..6).map(|i| &kept[i]).collect();
        let t = union_total(&every);
        let excl_sum: u64 = every.iter().map(|r| r.total.exclusive_bytes).sum();
        assert!(t.exclusive_bytes > excl_sum);
        assert!(t.unverified_bytes >= 700 + 777);
    }

    /// D16: the root deleted after the scan fails the row; once it is back, a retry works.
    #[test]
    fn accounting_root_gone_fails_and_retry_works() {
        let fx = fixture();
        let root = fx.path().join("cache");
        write_file(&root.join("a"), 100);
        let s = folder(1, &root, 100);
        fs::remove_dir_all(&root).unwrap();
        assert_eq!(one(&s).unwrap_err(), Failure::RootUnreadable);
        write_file(&root.join("a"), 100);
        let r = one(&s).unwrap().total;
        assert!(r.exclusive_bytes >= 100 && r.unverified_bytes == 0, "{r:?}");
        assert_eq!(r.failure, None);
    }

    #[test]
    fn accounting_root_unreadable_fails() {
        let fx = fixture();
        let root = fx.path().join("cache");
        write_file(&root.join("a"), 100);
        let _deny = deny_list(&root);
        assert_eq!(
            one(&folder(1, &root, 100)).unwrap_err(),
            Failure::RootUnreadable
        );
    }

    /// D16 (user 2026-11-12): a subfolder readable during the scan but not now fails a selected
    /// row; the M2 allow list leaves it out and its scan-time bytes become unverified.
    #[test]
    fn accounting_subfolder_unreadable_since_scan() {
        let fx = fixture();
        let root = fx.path().join("cache");
        write_file(&root.join("locked").join("f"), 500);
        write_file(&root.join("ok"), 100);
        let spy = Spy::default();
        let none = SyncRootDetection::default();
        {
            let _deny = deny_list(&root.join("locked"));
            assert_eq!(
                one_with(&folder(1, &root, 600), &spy, &none).unwrap_err(),
                Failure::SubfolderUnreadable
            );
            let m2 = Scope::folder(1, root.clone(), 600, OnUnreadable::Skip);
            let r = one_with(&m2, &spy, &none).unwrap().total;
            assert_eq!((r.exclusive_bytes, r.unverified_bytes), (4096, 500));
        }
        // ACL restored: a retry is counted in full.
        let r = one_with(&folder(1, &root, 600), &spy, &none).unwrap().total;
        assert_eq!((r.exclusive_bytes, r.unverified_bytes), (8192, 0));
    }

    /// D16: a folder already unreadable during the scan is not in the scan-time bytes, so the
    /// M2 allow list's result is unchanged by it ("폴더 1개 크기 모름" comes from the walk).
    #[test]
    fn accounting_folder_unreadable_since_before_scan_adds_nothing() {
        let fx = fixture();
        let root = fx.path().join("cache");
        write_file(&root.join("locked").join("f"), 500);
        write_file(&root.join("ok"), 100);
        let _deny = deny_list(&root.join("locked"));
        let m2 = Scope::folder(1, root.clone(), 100, OnUnreadable::Skip);
        let r = one_with(&m2, &Spy::default(), &SyncRootDetection::default())
            .unwrap()
            .total;
        assert_eq!((r.exclusive_bytes, r.unverified_bytes), (4096, 0));
    }

    /// D16: files deleted since the scan leave the difference as unverified; files added never
    /// make it negative.
    #[test]
    fn accounting_scan_bytes_remainder_is_unverified_and_never_negative() {
        let fx = fixture();
        let root = fx.path().join("cache");
        write_file(&root.join("a"), 300);
        write_file(&root.join("b"), 200);
        let s = folder(1, &root, 500);
        let none = SyncRootDetection::default();
        fs::remove_file(root.join("b")).unwrap();
        let r = one_with(&s, &Spy::default(), &none).unwrap().total;
        assert_eq!(
            (r.exclusive_bytes, r.unverified_bytes, r.unverified_files),
            (4096, 200, 0)
        );
        write_file(&root.join("c"), 1_000);
        let r = one_with(&s, &Spy::default(), &none).unwrap().total;
        assert_eq!((r.exclusive_bytes, r.unverified_bytes), (8192, 0));
    }

    /// D23: Temp members gone since the scan are skipped, their bytes unverified and counted;
    /// with every member gone the row fails.
    #[test]
    fn accounting_temp_members_gone_are_skipped_then_all_gone_fails() {
        let fx = fixture();
        let temp = fx.path().join("Temp");
        let (d1, f2, d3) = (temp.join("old1"), temp.join("old2.tmp"), temp.join("old3"));
        write_file(&d1.join("x"), 300);
        write_file(&f2, 200);
        write_file(&d3.join("y"), 100);
        let s = multi(&[(&d1, 300), (&f2, 200), (&d3, 100)]);
        let none = SyncRootDetection::default();
        let r = one_with(&s, &Spy::default(), &none).unwrap().total;
        assert_eq!(
            (r.exclusive_bytes, r.unverified_bytes, r.vanished_roots),
            (3 * 4096, 0, 0)
        );

        fs::remove_file(&f2).unwrap();
        let r = one_with(&s, &Spy::default(), &none).unwrap().total;
        assert_eq!(
            (r.exclusive_bytes, r.unverified_bytes, r.vanished_roots),
            (2 * 4096, 200, 1)
        );

        fs::remove_dir_all(&d1).unwrap();
        fs::remove_dir_all(&d3).unwrap();
        assert_eq!(one(&s).unwrap_err(), Failure::RootUnreadable);
    }

    #[test]
    fn accounting_temp_member_unreadable_fails_the_row() {
        let fx = fixture();
        let temp = fx.path().join("Temp");
        let (d1, d2) = (temp.join("old1"), temp.join("old2"));
        write_file(&d1.join("x"), 300);
        write_file(&d2.join("y"), 100);
        let _deny = deny_list(&d1);
        assert_eq!(
            one(&multi(&[(&d1, 300), (&d2, 100)])).unwrap_err(),
            Failure::SubfolderUnreadable
        );
    }

    /// M2: a failed scope sends a failed update for each of its nodes, and the next scope still runs.
    #[test]
    fn accounting_run_marks_every_node_of_a_failed_scope() {
        let fx = fixture();
        let gone = fx.path().join("gone");
        let ok = fx.path().join("ok");
        write_file(&ok.join("a"), 10);
        let r = run_collect(
            &[
                scope(&gone, &[(1, &gone), (2, &gone.join("sub"))]),
                scope(&ok, &[(3, &ok)]),
            ],
            &Spy::default(),
            &SyncRootDetection::default(),
        );
        assert_eq!(r[&1].failure, Some(Failure::RootUnreadable));
        assert_eq!(r[&2].failure, Some(Failure::RootUnreadable));
        assert_eq!((r[&3].failure, r[&3].exclusive_bytes), (None, 4096));
    }

    /// Why ClearCache's WinSxS split runs ~1% above DISM: run the same accounting twice,
    /// once with on-disk size (allocation) and once with EndOfFile (no cluster rounding).
    /// Read-only. Run manually: `cargo test winsxs_rounding -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn winsxs_rounding_explains_gap_to_dism() {
        struct EofOnly;
        impl FileOpener for EofOnly {
            fn open_info(&self, path: &Path) -> Result<FileInfo, String> {
                let i = Win32Opener.open_info(path)?;
                Ok(FileInfo {
                    disk_bytes: i.end_of_file,
                    ..i
                })
            }
        }
        let root = paths::windows_dir().unwrap().join("WinSxS");
        let s = scope(&root, &[(1, &root)]);
        let gb = |b: u64| b as f64 / 1e9; // DISM's GB
        for (name, opener) in [("disk", &Win32Opener as &dyn FileOpener), ("eof", &EofOnly)] {
            let r = run_collect(
                std::slice::from_ref(&s),
                opener,
                &SyncRootDetection::default(),
            );
            let u = &r[&1];
            println!(
                "{name}: exclusive={} ({:.2} GB) shared={} ({:.2} GB) total={:.2} GB unverified={}",
                u.exclusive_bytes,
                gb(u.exclusive_bytes),
                u.shared_bytes,
                gb(u.shared_bytes),
                gb(u.exclusive_bytes + u.shared_bytes),
                u.unverified_files
            );
        }
    }

    /// D11: compare handle-based sizes with `GetCompressedFileSizeW` on 100 WinSxS files.
    /// Read-only. Run manually: `cargo test winsxs_size_source -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn winsxs_size_source_matches_compressed_file_size() {
        use windows::core::HSTRING;
        use windows::Win32::Storage::FileSystem::GetCompressedFileSizeW;

        let root = paths::windows_dir().unwrap().join("WinSxS");
        let mut samples = Vec::new();
        let mut stack = vec![root];
        while let Some(d) = stack.pop() {
            let Ok(rd) = fs::read_dir(&d) else { continue };
            for e in rd.flatten() {
                let Ok(m) = e.metadata() else { continue };
                if m.is_dir() && !m.file_type().is_symlink() {
                    stack.push(e.path());
                } else if m.is_file() && samples.len() < 100 {
                    samples.push((e.path(), m.len()));
                }
            }
            if samples.len() >= 100 {
                break;
            }
        }
        // gcfs equals the compressed size for compressed/WOF files and EndOfFile otherwise.
        let (mut same, mut diff, mut failed) = (0, 0, 0);
        let (mut eq_disk, mut eq_eof, mut stale_listing) = (0, 0, 0);
        for (p, listed) in &samples {
            let Ok(info) = Win32Opener.open_info(p) else {
                failed += 1;
                continue;
            };
            let mut high = 0u32;
            let low =
                unsafe { GetCompressedFileSizeW(&HSTRING::from(p.as_os_str()), Some(&mut high)) };
            let gcfs = ((high as u64) << 32) | low as u64;
            eq_disk += (gcfs == info.disk_bytes) as u32;
            eq_eof += (gcfs == info.end_of_file) as u32;
            stale_listing += (*listed != info.end_of_file) as u32;
            if gcfs == info.disk_bytes || gcfs == info.end_of_file {
                same += 1;
            } else {
                diff += 1;
                println!(
                    "DIFF {} listed={} eof={} disk={} gcfs={} links={}",
                    p.display(),
                    listed,
                    info.end_of_file,
                    info.disk_bytes,
                    gcfs,
                    info.links
                );
            }
        }
        println!(
            "samples={} same={same} diff={diff} open_failed={failed} \
             gcfs==disk:{eq_disk} gcfs==eof:{eq_eof} listing!=eof:{stale_listing}",
            samples.len()
        );
    }
}
