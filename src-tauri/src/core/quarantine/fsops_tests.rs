//! `fsops` on fixtures under `C:\ClearCache_TestZone\scan-tests\`, and the T1 experiments
//! (`t1_exp_*`) whose results the M4 plan records ("T1 실험 기록").

use super::*;
use crate::core::paths;
use crate::core::quarantine::guard;
use crate::core::testzone::{fixture, junction, write_file, write_verbatim};
use std::fs;
use std::os::windows::fs::OpenOptionsExt;

fn w() -> DiskWrite {
    guard::begin().expect("tests run unelevated")
}

fn os(s: &str) -> &OsStr {
    OsStr::new(s)
}

/// `path`'s folder as a chain and the item in it, opened to move.
fn item(path: &Path) -> (Chain, Handle) {
    let chain = hold_chain(path.parent().unwrap()).unwrap();
    let h = open_in(chain.dir(), path.file_name().unwrap(), Access::Move).unwrap();
    (chain, h)
}

/// A quarantine-like container `<fx>\q\c` created through `fsops`.
fn container(root: &Path) -> (Chain, Handle) {
    fs::create_dir_all(root.join("q")).unwrap();
    let q = hold_chain(&root.join("q")).unwrap();
    let c = create_dir_in(&w(), q.dir(), os("c"), None).unwrap();
    (q, c)
}

/// Holds `path` open with `share` (FILE_SHARE_* bits) until dropped.
fn hold(path: &Path, share: u32) -> fs::File {
    fs::OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(share)
        .open(path)
        .unwrap()
}

const R: u32 = 1;
const W: u32 = 2;
const D: u32 = 4;

// ----- chain -----

#[test]
fn t1_chain_opens_each_folder_and_refuses_a_link() {
    let fx = fixture();
    let a = fx.path().join("a").join("b");
    fs::create_dir_all(&a).unwrap();
    let chain = hold_chain(&a).unwrap();
    assert_eq!(chain.path(), a);
    assert!(paths::same_path(&final_path(chain.dir()).unwrap(), &a));
    junction(&fx.path().join("j"), &fx.path().join("a"));
    match hold_chain(&fx.path().join("j").join("b")) {
        Err(FsError::Reparse(p)) => assert_eq!(p, fx.path().join("j")),
        other => panic!("expected Reparse, got {other:?}"),
    }
    for bad in [r"a\b", "relative", r"\\server\share\x", r"C:\a\..\b"] {
        assert!(
            matches!(hold_chain(Path::new(bad)), Err(FsError::BadName(_))),
            "{bad}"
        );
    }
}

#[test]
fn t1_held_chain_blocks_renaming_its_folders() {
    let fx = fixture();
    let a = fx.path().join("a");
    fs::create_dir_all(a.join("b")).unwrap();
    let chain = hold_chain(&a.join("b")).unwrap();
    assert!(fs::rename(&a, fx.path().join("a2")).is_err());
    assert!(fs::rename(a.join("b"), a.join("b2")).is_err());
    drop(chain);
    fs::rename(&a, fx.path().join("a2")).unwrap();
}

#[test]
fn t1_open_in_takes_one_plain_name() {
    let fx = fixture();
    let chain = hold_chain(fx.path()).unwrap();
    for bad in ["", ".", "..", r"a\b", "a/b", "a:b", "x::$DATA"] {
        assert!(
            matches!(
                open_in(chain.dir(), os(bad), Access::Look),
                Err(FsError::BadName(_))
            ),
            "{bad:?}"
        );
    }
    assert_eq!(
        open_in(chain.dir(), os("missing"), Access::Look).unwrap_err(),
        FsError::NotFound
    );
}

// ----- moving -----

#[test]
fn t1_rename_moves_a_folder_and_a_file_keeping_identity() {
    let fx = fixture();
    write_file(&fx.path().join(r"src\dir\inner\a.bin"), 100);
    write_file(&fx.path().join(r"src\f.txt"), 10);
    let (_q, c) = container(fx.path());
    write_file(&fx.path().join(r"src\a"), 1);
    for name in ["dir", "f.txt", "a"] {
        let (_chain, h) = item(&fx.path().join("src").join(name));
        let before = info(&h).unwrap().id;
        rename_into(&w(), &h, &c, os(name)).unwrap();
        let moved = fx.path().join(r"q\c").join(name);
        assert!(moved.exists() && !fx.path().join("src").join(name).exists());
        assert_eq!(
            info(&h).unwrap().id,
            before,
            "the handle follows the object"
        );
        let reopened = open_in(&c, os(name), Access::Look).unwrap();
        assert_eq!(info(&reopened).unwrap().id, before);
    }
    // The created folder is held with DELETE and without delete sharing: a chain through it
    // cannot be opened until the handle is closed.
    assert!(matches!(
        hold_chain(&fx.path().join(r"q\c")),
        Err(FsError::InUse(_))
    ));
    drop(c);
    hold_chain(&fx.path().join(r"q\c")).unwrap();
    assert!(fx.path().join(r"q\c\dir\inner\a.bin").exists());
}

#[test]
fn t1_rename_never_replaces() {
    let fx = fixture();
    write_file(&fx.path().join(r"src\x.bin"), 10);
    let (_q, c) = container(fx.path());
    write_file(&fx.path().join(r"q\c\x.bin"), 20);
    let (_chain, h) = item(&fx.path().join(r"src\x.bin"));
    assert_eq!(
        rename_into(&w(), &h, &c, os("x.bin")),
        Err(FsError::NameCollision)
    );
    assert_eq!(
        fs::metadata(fx.path().join(r"src\x.bin")).unwrap().len(),
        10
    );
    assert_eq!(
        fs::metadata(fx.path().join(r"q\c\x.bin")).unwrap().len(),
        20
    );
}

#[test]
fn t1_outside_testzone_is_refused_before_anything_happens() {
    let win = hold_chain(&paths::windows_dir().unwrap()).unwrap();
    let w = w();
    assert!(matches!(
        create_dir_in(&w, win.dir(), os("clearcache-t1"), None),
        Err(FsError::Outside(_))
    ));
    assert!(matches!(
        delete_tree(&w, win.dir(), os("win.ini"), &mut |_| {}),
        Err(FsError::Outside(_))
    ));
    assert!(matches!(
        remove_empty_dir(&w, win.dir(), os("Temp")),
        Err(FsError::Outside(_))
    ));
    let fx = fixture();
    let dest = hold_chain(fx.path()).unwrap();
    let ini = open_in(win.dir(), os("win.ini"), Access::Look).unwrap();
    assert!(matches!(
        rename_into(&w, &ini, dest.dir(), os("win.ini")),
        Err(FsError::Outside(_))
    ));
    // And the other way round: a TestZone item into a folder outside.
    write_file(&fx.path().join("a.txt"), 1);
    let (_c, h) = item(&fx.path().join("a.txt"));
    assert!(matches!(
        rename_into(&w, &h, win.dir(), os("a.txt")),
        Err(FsError::Outside(_))
    ));
    assert!(fx.path().join("a.txt").exists());
}

// ----- creating -----

#[test]
fn t1_create_dir_with_protected_dacl() {
    let fx = fixture();
    let sid = guard::user_sid().unwrap();
    let sddl = format!("D:P(A;OICI;FA;;;{sid})(A;OICI;FA;;;SY)");
    let sd = SecurityDescriptor::from_sddl(&sddl).unwrap();
    let parent = hold_chain(fx.path()).unwrap();
    let h = create_dir_in(&w(), parent.dir(), os("sid"), Some(&sd)).unwrap();
    let got = security_sddl(&h).unwrap();
    assert!(got.starts_with(&format!("O:{sid}")), "{got}");
    assert!(got.contains("D:P"), "inheritance cut: {got}");
    assert!(
        got.contains(&format!(";;;{sid})")) && got.contains(";;;SY)"),
        "{got}"
    );
    assert!(!got.contains(";;;BA)") && !got.contains(";;;BU)"), "{got}");
    // Exists already: refused, not reused.
    assert!(matches!(
        create_dir_in(&w(), parent.dir(), os("sid"), Some(&sd)),
        Err(FsError::NameCollision)
    ));
    // A child created inside inherits the protected DACL.
    let child = create_dir_in(&w(), &h, os("2026-12-29"), None).unwrap();
    let inherited = security_sddl(&child).unwrap();
    assert!(inherited.contains(&format!("{sid})")), "{inherited}");
    assert!(!inherited.contains(";;;BU)"), "{inherited}");
}

// ----- listing and deleting -----

#[test]
fn t1_list_keeps_names_exactly() {
    let fx = fixture();
    let odd = format!("{}\\a{}b.txt", fx.path().display(), '\u{AC00}');
    write_file(Path::new(&odd), 3);
    write_verbatim(&fx.path().join("trail. "), 4);
    fs::create_dir(fx.path().join("sub")).unwrap();
    // A name with an unpaired surrogate (valid on NTFS, not UTF-16): kept as its exact units.
    let lone = OsString::from_wide(&[0x78, 0xD800, 0x79]);
    fs::write(fx.path().join(&lone), b"xy").unwrap();
    let chain = hold_chain(fx.path().parent().unwrap()).unwrap();
    let name: Vec<u16> = fx.path().file_name().unwrap().encode_wide().collect();
    let dir = nt_open(
        Some(chain.dir()),
        &name,
        FILE_LIST_DIRECTORY,
        SHARE_ALL,
        FILE_OPEN,
        FILE_DIRECTORY_FILE,
        None,
    )
    .unwrap();
    let entries = list(&dir).unwrap();
    let found = entries
        .iter()
        .find(|e| e.name == lone)
        .expect("the lone surrogate name");
    assert_eq!(
        found.name.encode_wide().collect::<Vec<_>>(),
        [0x78, 0xD800, 0x79]
    );
    assert_eq!(found.size, 2);
    let mut names: Vec<_> = entries
        .into_iter()
        .filter(|e| e.name != lone)
        .map(|e| (e.name.to_string_lossy().into_owned(), e.is_dir(), e.size))
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            ("a\u{AC00}b.txt".to_string(), false, 3),
            ("sub".to_string(), true, 0),
            ("trail. ".to_string(), false, 4),
        ]
    );
}

#[test]
fn t1_delete_tree_removes_everything_counting_entries() {
    let fx = fixture();
    let item = fx.path().join("item");
    write_file(&item.join(r"a\b\c.bin"), 100);
    write_file(&item.join("top.txt"), 10);
    write_verbatim(&item.join("dots. "), 5);
    let ro = item.join(r"a\ro.txt");
    write_file(&ro, 7);
    let mut perm = fs::metadata(&ro).unwrap().permissions();
    perm.set_readonly(true);
    fs::set_permissions(&ro, perm).unwrap();
    let parent = hold_chain(fx.path()).unwrap();
    let mut seen = 0;
    let r = delete_tree(&w(), parent.dir(), os("item"), &mut |n| seen = n).unwrap();
    // 4 files + folders a, a\b and item.
    assert_eq!(
        r,
        DeleteReport {
            deleted: 7,
            ..Default::default()
        }
    );
    assert_eq!(seen, 7);
    assert!(!item.exists());
}

#[test]
fn t1_delete_tree_deletes_a_junction_not_its_target() {
    let fx = fixture();
    let outside = fx.path().join("outside");
    write_file(&outside.join("keep.txt"), 10);
    let item = fx.path().join("item");
    write_file(&item.join("x.bin"), 10);
    junction(&item.join("link"), &outside);
    // The item itself a junction: only the link goes.
    junction(&fx.path().join("toplink"), &outside);
    let parent = hold_chain(fx.path()).unwrap();
    let r = delete_tree(&w(), parent.dir(), os("item"), &mut |_| {}).unwrap();
    assert!(r.complete(), "{r:?}");
    assert_eq!(r.deleted, 3); // x.bin, the link, item
    let r = delete_tree(&w(), parent.dir(), os("toplink"), &mut |_| {}).unwrap();
    assert_eq!(r.deleted, 1);
    assert!(!fx.path().join("toplink").exists());
    assert!(
        outside.join("keep.txt").exists(),
        "S1: the target is untouched"
    );
}

#[test]
fn t1_delete_tree_goes_past_max_path() {
    let fx = fixture();
    let mut deep = fx.path().join("deep");
    for i in 0..300 {
        deep.push(format!("d{i:03}"));
    }
    write_verbatim(&deep.join("leaf.txt"), 1);
    let parent = hold_chain(fx.path()).unwrap();
    let r = delete_tree(&w(), parent.dir(), os("deep"), &mut |_| {}).unwrap();
    assert_eq!(r.deleted, 302);
    assert!(r.complete());
}

#[test]
fn t1_delete_tree_counts_what_it_could_not_remove_and_goes_on() {
    let fx = fixture();
    let item = fx.path().join("item");
    write_file(&item.join(r"locked\held.bin"), 1000);
    write_file(&item.join(r"locked\other.bin"), 10);
    write_file(&item.join("shared.bin"), 20);
    write_file(&item.join("z.bin"), 30);
    let locked = hold(&item.join(r"locked\held.bin"), R | W); // no delete sharing
    let shared = hold(&item.join("shared.bin"), R | W | D);
    let parent = hold_chain(fx.path()).unwrap();
    let r = delete_tree(&w(), parent.dir(), os("item"), &mut |_| {}).unwrap();
    // held.bin cannot be opened for delete; `locked` and `item` stay non-empty, which is
    // not counted again (the receipt counts what could not be removed).
    assert_eq!(r.failed, 1, "{r:?}");
    assert_eq!(r.errors.len(), 1);
    assert_eq!(r.remaining_bytes, 1000);
    assert_eq!(
        r.deleted, 3,
        "other.bin, shared.bin (POSIX, still open), z.bin"
    );
    assert!(matches!(r.errors[0].1, FsError::InUse(_)));
    assert_eq!(r.errors[0].0, Path::new(r"item\locked\held.bin"));
    assert!(
        !item.join("shared.bin").exists(),
        "POSIX delete: the name is gone at once"
    );
    drop(shared);
    drop(locked);
    // A retry finishes it (S5).
    let r = delete_tree(&w(), parent.dir(), os("item"), &mut |_| {}).unwrap();
    assert!(r.complete());
    assert!(!item.exists());
}

#[test]
fn t1_remove_empty_dir_only_when_empty() {
    let fx = fixture();
    fs::create_dir(fx.path().join("empty")).unwrap();
    write_file(&fx.path().join(r"full\a"), 1);
    let parent = hold_chain(fx.path()).unwrap();
    assert_eq!(
        remove_empty_dir(&w(), parent.dir(), os("full")),
        Err(FsError::NotEmpty)
    );
    remove_empty_dir(&w(), parent.dir(), os("empty")).unwrap();
    assert!(!fx.path().join("empty").exists());
}

#[test]
fn t1_free_space_of_the_testzone_volume() {
    let fx = fixture();
    assert!(free_space(fx.path()).unwrap() > 0);
    assert!(free_space(Path::new(r"\\server\share")).is_err());
}

// ----- T1 experiments (recorded in the M4 plan) -----

/// Moves `<fx>\src\dir` into a container while `setup` keeps something inside open.
fn move_dir_while(setup: impl FnOnce(&Path) -> Box<dyn std::any::Any>) -> Result<(), FsError> {
    let fx = fixture();
    let dir = fx.path().join(r"src\dir");
    write_file(&dir.join("f.bin"), 4096);
    fs::create_dir(dir.join("sub")).unwrap();
    let (_q, c) = container(fx.path());
    let keep = setup(&dir);
    let (_chain, h) = item(&dir);
    let r = rename_into(&w(), &h, &c, os("dir"));
    drop(keep);
    r
}

/// Opens `<fx>\src\f.bin` to move and moves it while another handle on it has `share`;
/// returns the open's or the move's failure, and whether the other handle still works.
fn move_file_while_open(share: u32) -> (Result<(), FsError>, bool) {
    let fx = fixture();
    let file = fx.path().join(r"src\f.bin");
    write_file(&file, 4096);
    let (_q, c) = container(fx.path());
    let mut keep = hold(&file, share);
    let chain = hold_chain(file.parent().unwrap()).unwrap();
    let r = open_in(chain.dir(), os("f.bin"), Access::Move)
        .and_then(|h| rename_into(&w(), &h, &c, os("f.bin")));
    let still_writable = std::io::Write::write_all(&mut keep, b"x").is_ok();
    (r, still_writable)
}

#[test]
fn t1_exp_file_rename_while_open() {
    let no_delete_share = move_file_while_open(R | W);
    let delete_share = move_file_while_open(R | W | D);
    eprintln!("T1-EXP file move, file open R|W (no delete share): {no_delete_share:?}");
    eprintln!("T1-EXP file move, file open R|W|D: {delete_share:?}");
    // Without delete sharing our open to move is refused; with it the move succeeds and the
    // other program keeps writing to the moved file. Only the app-running check (step 7)
    // stands in front of that case.
    assert!(matches!(no_delete_share, (Err(FsError::InUse(_)), true)));
    assert_eq!(delete_share, (Ok(()), true));
}

#[test]
fn t1_exp_dir_rename_with_open_file_inside() {
    let no_delete_share = move_dir_while(|d| Box::new(hold(&d.join("f.bin"), R | W)));
    let delete_share = move_dir_while(|d| Box::new(hold(&d.join("f.bin"), R | W | D)));
    let read_only_no_delete = move_dir_while(|d| {
        Box::new(
            fs::OpenOptions::new()
                .read(true)
                .share_mode(R)
                .open(d.join("f.bin"))
                .unwrap(),
        )
    });
    let sub_dir_handle = move_dir_while(|d| {
        Box::new(
            fs::OpenOptions::new()
                .read(true)
                .share_mode(R | W)
                .custom_flags(0x0200_0000) // FILE_FLAG_BACKUP_SEMANTICS
                .open(d.join("sub"))
                .unwrap(),
        )
    });
    let mapped = move_dir_while(|d| Box::new(map_view(&d.join("f.bin"))));
    eprintln!("T1-EXP dir rename, file open R|W (no delete share): {no_delete_share:?}");
    eprintln!("T1-EXP dir rename, file open R|W|D: {delete_share:?}");
    eprintln!("T1-EXP dir rename, file open read-only share R: {read_only_no_delete:?}");
    eprintln!("T1-EXP dir rename, sub folder open R|W: {sub_dir_handle:?}");
    eprintln!("T1-EXP dir rename, file mapped (opened R|W|D): {mapped:?}");
    // Any open handle inside a folder blocks renaming the folder, whatever it shares
    // (STATUS_ACCESS_DENIED), so a folder in use is never moved half-open.
    for r in [
        no_delete_share,
        delete_share,
        read_only_no_delete,
        sub_dir_handle,
        mapped,
    ] {
        assert!(matches!(r, Err(FsError::InUse(_))), "{r:?}");
    }
}

/// A file opened with full sharing and mapped into memory, as a program does with a cache
/// file; the view and handles live until the returned value drops.
fn map_view(path: &Path) -> impl std::any::Any {
    use windows::Win32::System::Memory::{
        CreateFileMappingW, MapViewOfFile, UnmapViewOfFile, FILE_MAP_READ, PAGE_READONLY,
    };
    struct Mapped(
        #[allow(dead_code)] // kept open until the view is unmapped
        fs::File,
        HANDLE,
        windows::Win32::System::Memory::MEMORY_MAPPED_VIEW_ADDRESS,
    );
    impl Drop for Mapped {
        fn drop(&mut self) {
            unsafe {
                let _ = UnmapViewOfFile(self.2);
                let _ = CloseHandle(self.1);
            }
        }
    }
    let f = fs::OpenOptions::new()
        .read(true)
        .share_mode(R | W | D)
        .open(path)
        .unwrap();
    use std::os::windows::io::AsRawHandle;
    let fh = HANDLE(f.as_raw_handle());
    let m = unsafe { CreateFileMappingW(fh, None, PAGE_READONLY, 0, 0, None) }.unwrap();
    let v = unsafe { MapViewOfFile(m, FILE_MAP_READ, 0, 0, 0) };
    assert!(!v.Value.is_null());
    Mapped(f, m, v)
}

#[test]
fn t1_exp_rename_with_source_parent_chain_held() {
    // The item's own parent is part of its chain, held without delete sharing.
    let fx = fixture();
    write_file(&fx.path().join(r"src\dir\a.bin"), 10);
    let (_q, c) = container(fx.path());
    let (chain, h) = item(&fx.path().join(r"src\dir"));
    let r = rename_into(&w(), &h, &c, os("dir"));
    eprintln!("T1-EXP rename out of a held parent: {r:?}");
    drop(chain);
    assert_eq!(r, Ok(()));
}

#[test]
fn t1_exp_rename_into_folder_opened_for_attributes_only() {
    // The destination as a plain chain folder: FILE_READ_ATTRIBUTES | FILE_TRAVERSE |
    // READ_CONTROL, no FILE_ADD_* rights on the handle itself.
    let fx = fixture();
    write_file(&fx.path().join(r"src\a.bin"), 10);
    fs::create_dir_all(fx.path().join("dest")).unwrap();
    let dest = hold_chain(&fx.path().join("dest")).unwrap();
    let (_chain, h) = item(&fx.path().join(r"src\a.bin"));
    let r = rename_into(&w(), &h, dest.dir(), os("a.bin"));
    eprintln!("T1-EXP rename into an attributes-only folder handle: {r:?}");
    assert_eq!(r, Ok(()));
}

#[test]
fn t1_exp_failed_rename_changes_nothing() {
    let fx = fixture();
    write_file(&fx.path().join(r"src\dir\f.bin"), 10);
    let (_q, c) = container(fx.path());
    let f = hold(&fx.path().join(r"src\dir\f.bin"), R | W);
    let (_chain, h) = item(&fx.path().join(r"src\dir"));
    let r = rename_into(&w(), &h, &c, os("dir"));
    drop(f);
    eprintln!("T1-EXP failed rename leaves source and container as they were: {r:?}");
    assert!(matches!(r, Err(FsError::InUse(_))), "{r:?}");
    assert!(fx.path().join(r"src\dir\f.bin").exists());
    assert!(!fx.path().join(r"q\c\dir").exists());
    assert_eq!(fs::read_dir(fx.path().join(r"q\c")).unwrap().count(), 0);
}

#[test]
fn t1_exp_posix_delete_frees_the_name_while_a_reader_has_it_open() {
    // With POSIX semantics the name goes at once even though another program still holds
    // the file (shared for delete); the old semantics would leave it until that handle closes,
    // and the folder could not be removed.
    let fx = fixture();
    write_file(&fx.path().join(r"item\held.bin"), 10);
    let keep = hold(&fx.path().join(r"item\held.bin"), R | W | D);
    let parent = hold_chain(fx.path()).unwrap();
    let r = delete_tree(&w(), parent.dir(), os("item"), &mut |_| {}).unwrap();
    let gone = !fx.path().join("item").exists();
    drop(keep);
    eprintln!("T1-EXP delete with the file held R|W|D: {r:?}, folder gone at once: {gone}");
    assert!(r.complete(), "{r:?}");
    assert_eq!(r.deleted, 2);
    assert!(gone);
}

/// T3 (D5): `look_at` names the same object the handle chain opens, does not follow a link at
/// its end, reads the drive root as its folder, and refuses what is not a plain drive path.
#[test]
fn t3_look_at_matches_the_chain_and_not_the_link() {
    let fx = fixture();
    let d = fx.path().join("d");
    write_file(&d.join("f.txt"), 10);
    junction(&fx.path().join("j"), &d);
    for p in [d.clone(), d.join("f.txt")] {
        let (_c, h) = item(&p);
        assert_eq!(look_at(&p).unwrap().id, info(&h).unwrap().id, "{p:?}");
    }
    let j = look_at(&fx.path().join("j")).unwrap();
    assert!(j.is_reparse());
    assert_ne!(j.id, look_at(&d).unwrap().id);
    let drive = look_at(Path::new(r"C:\")).unwrap();
    assert!(drive.is_dir && !drive.is_reparse());
    let verbatim = paths::verbatim(&d.join("f.txt"));
    assert_eq!(
        look_at(&verbatim).unwrap().id,
        look_at(&d.join("f.txt")).unwrap().id
    );
    assert_eq!(
        look_at(&fx.path().join("gone")).err(),
        Some(FsError::NotFound)
    );
    for bad in [r"d\f.txt", r"\\server\share\x", r"C:\a\..\b", r"C:d"] {
        assert!(
            matches!(look_at(Path::new(bad)), Err(FsError::BadName(_))),
            "{bad}"
        );
    }
}
