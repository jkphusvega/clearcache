//! Handle-based file operations for quarantine, restore and purge (M4 design 3, 5; eng review
//! D3). Nothing here rebuilds a path to reach something it already holds:
//!
//! - A path is opened one component at a time from the volume root, each folder relative to
//!   the handle of the one above (`NtCreateFile` with `RootDirectory`), never following a link
//!   ([`hold_chain`]). The folders stay open without delete sharing while the chain lives, so
//!   nobody can rename or replace them meanwhile.
//! - A move is a rename of the item's own handle into a folder given by handle
//!   (`NtSetInformationFile(FileRenameInformationEx)`, no replace) ([`rename_into`]). The Win32
//!   `SetFileInformationByHandle` documents `RootDirectory` as NULL, so it is not used. A move
//!   is never a copy (S10).
//! - A purge opens every entry relative to its parent's handle and lists folders through their
//!   handle; links are deleted as links, never entered (S1), and nothing is read (S8)
//!   ([`delete_tree`]).
//!
//! Every function that changes the disk takes a [`DiskWrite`] from `guard::begin`, and in debug
//! builds first checks the final path of the handle it changes against the TestZone.

use std::ffi::{c_void, OsStr, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Component, Path, PathBuf, Prefix};

use windows::core::{BOOL, HSTRING, PCWSTR, PWSTR};
use windows::Wdk::Foundation::OBJECT_ATTRIBUTES;
use windows::Wdk::Storage::FileSystem::{
    FileRenameInformation, FileRenameInformationEx, NtCreateFile, NtSetInformationFile,
    FILE_CREATE, FILE_DIRECTORY_FILE, FILE_NON_DIRECTORY_FILE, FILE_OPEN,
    FILE_OPEN_FOR_BACKUP_INTENT, FILE_OPEN_REPARSE_POINT, FILE_SYNCHRONOUS_IO_NONALERT,
    NTCREATEFILE_CREATE_DISPOSITION, NTCREATEFILE_CREATE_OPTIONS,
};
use windows::Win32::Foundation::{
    CloseHandle, LocalFree, ERROR_ACCESS_DENIED, ERROR_DIR_NOT_EMPTY, ERROR_FILE_NOT_FOUND,
    ERROR_INVALID_FUNCTION, ERROR_INVALID_PARAMETER, ERROR_LOCK_VIOLATION, ERROR_NOT_SUPPORTED,
    ERROR_NO_MORE_FILES, ERROR_PATH_NOT_FOUND, ERROR_SHARING_VIOLATION, HANDLE, HLOCAL, NTSTATUS,
    OBJ_CASE_INSENSITIVE, UNICODE_STRING,
};
use windows::Win32::Security::Authorization::{
    ConvertSecurityDescriptorToStringSecurityDescriptorW,
    ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo, SetSecurityInfo,
    SDDL_REVISION_1, SE_FILE_OBJECT,
};
use windows::Win32::Security::{
    GetSecurityDescriptorDacl, ACL, DACL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION,
    PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, SECURITY_DESCRIPTOR,
};
use windows::Win32::Storage::FileSystem::{
    FileAttributeTagInfo, FileBasicInfo, FileDispositionInfo, FileDispositionInfoEx,
    FileFullDirectoryInfo, FileFullDirectoryRestartInfo, FileIdInfo, FileStandardInfo,
    FlushFileBuffers, GetDiskFreeSpaceExW, GetFileInformationByHandleEx, GetFinalPathNameByHandleW,
    ReadFile, SetFileInformationByHandle, WriteFile, DELETE, FILE_ACCESS_RIGHTS, FILE_ADD_FILE,
    FILE_ADD_SUBDIRECTORY, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_READONLY,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_TAG_INFO, FILE_BASIC_INFO,
    FILE_DISPOSITION_FLAG_DELETE, FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE,
    FILE_DISPOSITION_FLAG_POSIX_SEMANTICS, FILE_DISPOSITION_INFO, FILE_DISPOSITION_INFO_EX,
    FILE_FLAGS_AND_ATTRIBUTES, FILE_FULL_DIR_INFO, FILE_ID_INFO, FILE_LIST_DIRECTORY,
    FILE_READ_ATTRIBUTES, FILE_READ_DATA, FILE_SHARE_DELETE, FILE_SHARE_MODE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, FILE_STANDARD_INFO, FILE_TRAVERSE, FILE_WRITE_ATTRIBUTES, FILE_WRITE_DATA,
    READ_CONTROL, SYNCHRONIZE, VOLUME_NAME_DOS, WRITE_DAC,
};
use windows::Win32::System::IO::IO_STATUS_BLOCK;

use super::guard::{self, DiskWrite};

// ----- errors -----

/// Why an operation failed. `InUse` is only for sharing violations, access denied and locks
/// (eng review C2); every other failure keeps its code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FsError {
    /// Another program holds it ("사용 중").
    InUse(String),
    /// The name already exists where it was going; nothing was replaced.
    NameCollision,
    /// The destination is on another volume; nothing was copied (S10).
    NotSameDevice,
    NotFound,
    /// A folder on the way is a link (S9).
    Reparse(PathBuf),
    /// Not a single plain name, or not a local drive path.
    BadName(String),
    /// A folder still holds entries.
    NotEmpty,
    /// Debug build, outside the TestZone.
    Outside(String),
    Other(String),
}

impl std::fmt::Display for FsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            // Access denied is grouped here (eng review C2), so it is named: the user then
            // looks for permissions as well as for another program (M4 audit Q-3).
            FsError::InUse(code) if is_access_denied(code) => {
                write!(f, "사용 중이거나 권한이 없음 ({code})")
            }
            FsError::InUse(code) => write!(f, "사용 중 ({code})"),
            FsError::NameCollision => f.write_str("같은 이름이 이미 있음"),
            FsError::NotSameDevice => f.write_str("다른 드라이브"),
            FsError::NotFound => f.write_str("찾을 수 없음"),
            FsError::Reparse(p) => write!(f, "링크가 있는 경로: {}", p.display()),
            FsError::BadName(n) => write!(f, "쓸 수 없는 이름: {n}"),
            FsError::NotEmpty => f.write_str("폴더가 비어 있지 않음"),
            FsError::Outside(e) => f.write_str(e),
            FsError::Other(code) => write!(f, "오류 {code}"),
        }
    }
}

const STATUS_ACCESS_DENIED: i32 = 0xC000_0022_u32 as i32;

/// The code `InUse` keeps is access denied (`STATUS_ACCESS_DENIED`, `ERROR_ACCESS_DENIED`).
fn is_access_denied(code: &str) -> bool {
    code == "NTSTATUS 0xC0000022" || code == "Win32 0x80070005"
}
const STATUS_SHARING_VIOLATION: i32 = 0xC000_0043_u32 as i32;
const STATUS_LOCK_NOT_GRANTED: i32 = 0xC000_0055_u32 as i32;
const STATUS_OBJECT_NAME_COLLISION: i32 = 0xC000_0035_u32 as i32;
const STATUS_OBJECT_NAME_NOT_FOUND: i32 = 0xC000_0034_u32 as i32;
const STATUS_OBJECT_PATH_NOT_FOUND: i32 = 0xC000_003A_u32 as i32;
const STATUS_NOT_SAME_DEVICE: i32 = 0xC000_00D4_u32 as i32;
const STATUS_DIRECTORY_NOT_EMPTY: i32 = 0xC000_0101_u32 as i32;
const STATUS_NOT_A_DIRECTORY: i32 = 0xC000_0103_u32 as i32;
const STATUS_FILE_IS_A_DIRECTORY: i32 = 0xC000_00BA_u32 as i32;
const STATUS_INVALID_INFO_CLASS: i32 = 0xC000_0003_u32 as i32;
const STATUS_INVALID_PARAMETER: i32 = 0xC000_000D_u32 as i32;

impl FsError {
    fn from_nt(st: NTSTATUS) -> FsError {
        let code = format!("NTSTATUS 0x{:08X}", st.0 as u32);
        match st.0 {
            STATUS_SHARING_VIOLATION | STATUS_ACCESS_DENIED | STATUS_LOCK_NOT_GRANTED => {
                FsError::InUse(code)
            }
            STATUS_OBJECT_NAME_COLLISION => FsError::NameCollision,
            STATUS_NOT_SAME_DEVICE => FsError::NotSameDevice,
            STATUS_OBJECT_NAME_NOT_FOUND | STATUS_OBJECT_PATH_NOT_FOUND => FsError::NotFound,
            STATUS_DIRECTORY_NOT_EMPTY => FsError::NotEmpty,
            _ => FsError::Other(code),
        }
    }

    fn from_win32(e: &windows::core::Error) -> FsError {
        let is = |w: windows::Win32::Foundation::WIN32_ERROR| e.code() == w.to_hresult();
        let code = format!("Win32 0x{:08X}", e.code().0 as u32);
        if is(ERROR_SHARING_VIOLATION) || is(ERROR_ACCESS_DENIED) || is(ERROR_LOCK_VIOLATION) {
            FsError::InUse(code)
        } else if is(ERROR_FILE_NOT_FOUND) || is(ERROR_PATH_NOT_FOUND) {
            FsError::NotFound
        } else if is(ERROR_DIR_NOT_EMPTY) {
            FsError::NotEmpty
        } else {
            FsError::Other(code)
        }
    }
}

// ----- handles and information -----

/// An open file or folder, closed on drop.
#[derive(Debug)]
pub struct Handle(HANDLE);

// A kernel handle may be used and closed from any thread.
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// `FILE_ID_INFO`: which object this is, on which volume.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FileId {
    pub volume: u64,
    pub id: [u8; 16],
}

impl FileId {
    /// For the records: `<volume hex>:<id hex>`.
    pub fn to_hex(&self) -> String {
        let id: String = self.id.iter().rev().map(|b| format!("{b:02x}")).collect();
        format!("{:016x}:{id}", self.volume)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Info {
    pub id: FileId,
    pub attributes: u32,
    pub reparse_tag: u32,
    pub is_dir: bool,
    /// End of file; 0 for folders.
    pub size: u64,
}

impl Info {
    /// A junction, symbolic link, mount point or cloud placeholder: removed as itself, never
    /// entered (S1, S8, S9).
    pub fn is_reparse(&self) -> bool {
        self.attributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
    }
}

pub fn info(h: &Handle) -> Result<Info, FsError> {
    let mut id = FILE_ID_INFO::default();
    let mut tag = FILE_ATTRIBUTE_TAG_INFO::default();
    let mut std_info = FILE_STANDARD_INFO::default();
    unsafe {
        GetFileInformationByHandleEx(
            h.0,
            FileIdInfo,
            &mut id as *mut _ as *mut c_void,
            size_of::<FILE_ID_INFO>() as u32,
        )
        .and_then(|_| {
            GetFileInformationByHandleEx(
                h.0,
                FileAttributeTagInfo,
                &mut tag as *mut _ as *mut c_void,
                size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
            )
        })
        .and_then(|_| {
            GetFileInformationByHandleEx(
                h.0,
                FileStandardInfo,
                &mut std_info as *mut _ as *mut c_void,
                size_of::<FILE_STANDARD_INFO>() as u32,
            )
        })
    }
    .map_err(|e| FsError::from_win32(&e))?;
    let is_dir = tag.FileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0;
    Ok(Info {
        id: FileId {
            volume: id.VolumeSerialNumber,
            id: id.FileId.Identifier,
        },
        attributes: tag.FileAttributes,
        reparse_tag: tag.ReparseTag,
        is_dir,
        size: if is_dir { 0 } else { std_info.EndOfFile as u64 },
    })
}

/// FILETIME of the later of the object's creation and last write (D10: a Temp member's age,
/// as the walk measures it).
pub fn touch(h: &Handle) -> Result<u64, FsError> {
    let mut basic = FILE_BASIC_INFO::default();
    unsafe {
        GetFileInformationByHandleEx(
            h.0,
            FileBasicInfo,
            &mut basic as *mut _ as *mut c_void,
            size_of::<FILE_BASIC_INFO>() as u32,
        )
    }
    .map_err(|e| FsError::from_win32(&e))?;
    Ok(basic.CreationTime.max(basic.LastWriteTime).max(0) as u64)
}

/// Where the handle's object is now (`C:\…`), links resolved.
pub fn final_path(h: &Handle) -> Result<PathBuf, FsError> {
    let mut buf = vec![0u16; 512];
    let n = loop {
        let n = unsafe { GetFinalPathNameByHandleW(h.0, &mut buf, VOLUME_NAME_DOS) } as usize;
        if n == 0 {
            return Err(FsError::from_win32(&windows::core::Error::from_thread()));
        }
        if n < buf.len() {
            break n;
        }
        buf.resize(n + 1, 0);
    };
    Ok(PathBuf::from(plain_wide(&buf[..n])))
}

/// `\\?\C:\x` → `C:\x`, `\\?\UNC\s\x` → `\\s\x`. Done on the text: `Path::strip_prefix` works
/// on components, and `\\?\C:` is a single prefix component, so it never matched (T4).
fn plain_wide(w: &[u16]) -> OsString {
    let unc: Vec<u16> = r"\\?\UNC\".encode_utf16().collect();
    let verbatim: Vec<u16> = r"\\?\".encode_utf16().collect();
    if w.starts_with(&unc) {
        let mut out: Vec<u16> = r"\\".encode_utf16().collect();
        out.extend_from_slice(&w[unc.len()..]);
        OsString::from_wide(&out)
    } else if w.starts_with(&verbatim) {
        OsString::from_wide(&w[verbatim.len()..])
    } else {
        OsString::from_wide(w)
    }
}

/// Debug builds: the object behind `h` must be inside the TestZone before it is changed.
fn permit(_w: &DiskWrite, h: &Handle) -> Result<(), FsError> {
    if cfg!(debug_assertions) {
        guard::check_testzone(&final_path(h)?).map_err(FsError::Outside)?;
    }
    Ok(())
}

// ----- opening -----

/// One plain name: not empty, not `.`/`..`, no separators or stream (`:`).
fn component(name: &OsStr) -> Result<Vec<u16>, FsError> {
    let w: Vec<u16> = name.encode_wide().collect();
    let bad = w.is_empty()
        || w == [b'.' as u16]
        || w == [b'.' as u16, b'.' as u16]
        || w.iter()
            .any(|&c| c == b'\\' as u16 || c == b'/' as u16 || c == b':' as u16 || c == 0);
    if bad || w.len() > 255 {
        return Err(FsError::BadName(name.to_string_lossy().into_owned()));
    }
    Ok(w)
}

/// `NtCreateFile`, relative to `root` when given. Always synchronous, never following a link
/// (`FILE_OPEN_REPARSE_POINT`), with backup intent so folders open.
fn nt_open(
    root: Option<&Handle>,
    name: &[u16],
    access: FILE_ACCESS_RIGHTS,
    share: FILE_SHARE_MODE,
    disposition: NTCREATEFILE_CREATE_DISPOSITION,
    options: NTCREATEFILE_CREATE_OPTIONS,
    sd: Option<&SecurityDescriptor>,
) -> Result<Handle, FsError> {
    nt_open_raw(root, name, access, share, disposition, options, sd).map_err(FsError::from_nt)
}

fn nt_open_raw(
    root: Option<&Handle>,
    name: &[u16],
    access: FILE_ACCESS_RIGHTS,
    share: FILE_SHARE_MODE,
    disposition: NTCREATEFILE_CREATE_DISPOSITION,
    options: NTCREATEFILE_CREATE_OPTIONS,
    sd: Option<&SecurityDescriptor>,
) -> Result<Handle, NTSTATUS> {
    let bytes = (name.len() * 2) as u16;
    let us = UNICODE_STRING {
        Length: bytes,
        MaximumLength: bytes,
        Buffer: PWSTR(name.as_ptr() as *mut u16),
    };
    let oa = OBJECT_ATTRIBUTES {
        Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: root.map(|r| r.0).unwrap_or_default(),
        ObjectName: &us,
        Attributes: OBJ_CASE_INSENSITIVE,
        SecurityDescriptor: sd.map_or(std::ptr::null(), |s| s.0 .0 as *const SECURITY_DESCRIPTOR),
        SecurityQualityOfService: std::ptr::null(),
    };
    let mut h = HANDLE::default();
    let mut iosb = IO_STATUS_BLOCK::default();
    let st = unsafe {
        NtCreateFile(
            &mut h,
            access | SYNCHRONIZE,
            &oa,
            &mut iosb,
            None,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            share,
            disposition,
            options
                | FILE_SYNCHRONOUS_IO_NONALERT
                | FILE_OPEN_FOR_BACKUP_INTENT
                | FILE_OPEN_REPARSE_POINT,
            None,
            0,
        )
    };
    if st.is_err() {
        return Err(st);
    }
    Ok(Handle(h))
}

const SHARE_ALL: FILE_SHARE_MODE =
    FILE_SHARE_MODE(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0 | FILE_SHARE_DELETE.0);
/// Held folders: others may read and write inside, but not rename or delete the folder.
const SHARE_NO_DELETE: FILE_SHARE_MODE = FILE_SHARE_MODE(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0);

/// The folders from the volume root down to `dir`, each opened relative to the one above,
/// checked not to be a link, and held without delete sharing while this lives.
#[derive(Debug)]
pub struct Chain {
    handles: Vec<Handle>,
    path: PathBuf,
}

impl Chain {
    /// The folder at the end of the chain.
    pub fn dir(&self) -> &Handle {
        self.handles
            .last()
            .expect("a chain has at least the volume root")
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// Opens `dir` (a local drive path such as `C:\a\b`) as a [`Chain`]. A link anywhere on the way
/// fails with `Reparse`; nothing is followed.
pub fn hold_chain(dir: &Path) -> Result<Chain, FsError> {
    let bad = || FsError::BadName(dir.display().to_string());
    let mut comps = dir.components();
    let letter = match comps.next() {
        Some(Component::Prefix(p)) => match p.kind() {
            Prefix::Disk(l) | Prefix::VerbatimDisk(l) => l,
            _ => return Err(bad()),
        },
        _ => return Err(bad()),
    };
    if comps.next() != Some(Component::RootDir) {
        return Err(bad());
    }
    // Every name is checked before anything is opened, so a bad path never touches the disk.
    let names = comps
        .map(|c| match c {
            Component::Normal(name) => Ok((name, component(name)?)),
            _ => Err(bad()),
        })
        .collect::<Result<Vec<_>, _>>()?;
    let root_name: Vec<u16> = format!(r"\??\{}:\", letter as char)
        .encode_utf16()
        .collect();
    let root = nt_open(
        None,
        &root_name,
        FILE_READ_ATTRIBUTES | FILE_TRAVERSE,
        SHARE_ALL,
        FILE_OPEN,
        FILE_DIRECTORY_FILE,
        None,
    )?;
    let mut chain = Chain {
        handles: vec![root],
        path: PathBuf::from(format!(r"{}:\", letter as char)),
    };
    for (name, wide) in names {
        chain.path.push(name);
        let h = nt_open(
            Some(chain.dir()),
            &wide,
            FILE_READ_ATTRIBUTES | FILE_TRAVERSE | READ_CONTROL,
            SHARE_NO_DELETE,
            FILE_OPEN,
            FILE_DIRECTORY_FILE,
            None,
        )?;
        if info(&h)?.is_reparse() {
            return Err(FsError::Reparse(chain.path.clone()));
        }
        chain.handles.push(h);
    }
    Ok(chain)
}

/// Which object `path` (a local drive path) is, read without following a link at its end
/// and shared fully, so it never blocks another program. For the scan's record (M4 eng review
/// D5); the folders on the way are not held, `hold_chain` does that right before a move.
pub fn look_at(path: &Path) -> Result<Info, FsError> {
    let bad = || FsError::BadName(path.display().to_string());
    let mut comps = path.components();
    let letter = match comps.next() {
        Some(Component::Prefix(p)) => match p.kind() {
            Prefix::Disk(l) | Prefix::VerbatimDisk(l) => l,
            _ => return Err(bad()),
        },
        _ => return Err(bad()),
    };
    if comps.next() != Some(Component::RootDir) {
        return Err(bad());
    }
    let mut wide: Vec<u16> = format!(r"\??\{}:", letter as char).encode_utf16().collect();
    for c in comps {
        let Component::Normal(name) = c else {
            return Err(bad());
        };
        wide.push(b'\\' as u16);
        wide.extend(component(name)?);
    }
    // `\??\C:` alone is the volume, not its root folder.
    if wide.ends_with(&[b':' as u16]) {
        wide.push(b'\\' as u16);
    }
    if wide.len() > u16::MAX as usize / 2 {
        return Err(bad());
    }
    let h = nt_open(
        None,
        &wide,
        FILE_READ_ATTRIBUTES,
        SHARE_ALL,
        FILE_OPEN,
        NTCREATEFILE_CREATE_OPTIONS(0),
        None,
    )?;
    info(&h)
}

/// What an item is opened for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// To look at: attributes and identity only.
    Look,
    /// To move: also `DELETE` (renaming needs it), shared for reading and writing but not
    /// for delete (M4 audit Q-1): while this handle is open no other program can rename or
    /// delete the item, so every check that reads it by path sees what will move. The open
    /// fails as in use only when another program already has it open with delete access, and
    /// the rename would have failed then too.
    Move,
}

/// Opens `name` inside `parent` without following a link.
pub fn open_in(parent: &Handle, name: &OsStr, access: Access) -> Result<Handle, FsError> {
    let wide = component(name)?;
    let (rights, share) = match access {
        Access::Look => (FILE_READ_ATTRIBUTES, SHARE_ALL),
        Access::Move => (FILE_READ_ATTRIBUTES | DELETE, SHARE_NO_DELETE),
    };
    nt_open(
        Some(parent),
        &wide,
        rights,
        share,
        FILE_OPEN,
        NTCREATEFILE_CREATE_OPTIONS(0),
        None,
    )
}

/// Opens the folder `name` inside `parent` to list it, held like a chain folder (no delete
/// sharing) and checked not to be a link.
pub fn hold_dir_in(parent: &Handle, name: &OsStr) -> Result<Handle, FsError> {
    let wide = component(name)?;
    let h = nt_open(
        Some(parent),
        &wide,
        FILE_READ_ATTRIBUTES | FILE_TRAVERSE | FILE_LIST_DIRECTORY | READ_CONTROL,
        SHARE_NO_DELETE,
        FILE_OPEN,
        FILE_DIRECTORY_FILE,
        None,
    )?;
    if info(&h)?.is_reparse() {
        return Err(FsError::Reparse(PathBuf::from(name)));
    }
    Ok(h)
}

// ----- small files (manifests) -----

/// Creates the file `name` inside `parent` with `bytes`, failing if the name exists, and
/// flushes it to disk before returning (a manifest is written before the move it describes).
pub fn create_file_in(
    w: &DiskWrite,
    parent: &Handle,
    name: &OsStr,
    bytes: &[u8],
) -> Result<(), FsError> {
    permit(w, parent)?;
    let wide = component(name)?;
    let h = nt_open(
        Some(parent),
        &wide,
        FILE_WRITE_DATA | FILE_READ_ATTRIBUTES,
        FILE_SHARE_READ,
        FILE_CREATE,
        FILE_NON_DIRECTORY_FILE,
        None,
    )?;
    let mut done = 0usize;
    while done < bytes.len() {
        let mut n = 0u32;
        unsafe { WriteFile(h.0, Some(&bytes[done..]), Some(&mut n), None) }
            .map_err(|e| FsError::from_win32(&e))?;
        if n == 0 {
            return Err(FsError::Other("WriteFile wrote nothing".into()));
        }
        done += n as usize;
    }
    unsafe { FlushFileBuffers(h.0) }.map_err(|e| FsError::from_win32(&e))
}

/// Reads the plain file `name` inside `parent`, refusing links and anything over `max` bytes.
pub fn read_file_in(parent: &Handle, name: &OsStr, max: u64) -> Result<Vec<u8>, FsError> {
    let wide = component(name)?;
    let h = nt_open(
        Some(parent),
        &wide,
        FILE_READ_DATA | FILE_READ_ATTRIBUTES,
        FILE_SHARE_READ,
        FILE_OPEN,
        FILE_NON_DIRECTORY_FILE,
        None,
    )?;
    let i = info(&h)?;
    if i.is_reparse() {
        return Err(FsError::Reparse(PathBuf::from(name)));
    }
    if i.size > max {
        return Err(FsError::Other(format!("{} bytes, over {max}", i.size)));
    }
    let mut out = vec![0u8; i.size as usize];
    let mut done = 0usize;
    while done < out.len() {
        let mut n = 0u32;
        unsafe { ReadFile(h.0, Some(&mut out[done..]), Some(&mut n), None) }
            .map_err(|e| FsError::from_win32(&e))?;
        if n == 0 {
            break;
        }
        done += n as usize;
    }
    out.truncate(done);
    Ok(out)
}

// ----- security -----

/// Puts the DACL of `sd` on the folder `name` inside `parent` as a protected DACL (inheritance
/// cut) and passes it on to what is inside, for repairing the user's quarantine folder (S4).
pub fn set_protected_dacl(
    w: &DiskWrite,
    parent: &Handle,
    name: &OsStr,
    sd: &SecurityDescriptor,
) -> Result<(), FsError> {
    let wide = component(name)?;
    let h = nt_open(
        Some(parent),
        &wide,
        FILE_READ_ATTRIBUTES | READ_CONTROL | WRITE_DAC,
        SHARE_ALL,
        FILE_OPEN,
        FILE_DIRECTORY_FILE,
        None,
    )?;
    if info(&h)?.is_reparse() {
        return Err(FsError::Reparse(PathBuf::from(name)));
    }
    permit(w, &h)?;
    let mut present = BOOL::default();
    let mut defaulted = BOOL::default();
    let mut dacl: *mut ACL = std::ptr::null_mut();
    unsafe { GetSecurityDescriptorDacl(sd.0, &mut present, &mut dacl, &mut defaulted) }
        .map_err(|e| FsError::Other(e.message()))?;
    if !present.as_bool() || dacl.is_null() {
        return Err(FsError::Other("SDDL has no DACL".into()));
    }
    let rc = unsafe {
        SetSecurityInfo(
            h.0,
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            None,
            None,
            Some(dacl),
            None,
        )
    };
    if rc.is_err() {
        return Err(FsError::Other(format!("SetSecurityInfo {}", rc.0)));
    }
    Ok(())
}

// ----- moving -----

/// Moves the object behind `item` into `dest_dir` under `name`, never replacing (S10: a rename
/// on the same volume, never a copy). On failure nothing has changed.
pub fn rename_into(
    w: &DiskWrite,
    item: &Handle,
    dest_dir: &Handle,
    name: &OsStr,
) -> Result<(), FsError> {
    permit(w, item)?;
    permit(w, dest_dir)?;
    let wide = component(name)?;
    let header = std::mem::offset_of!(
        windows::Wdk::Storage::FileSystem::FILE_RENAME_INFORMATION,
        FileName
    );
    // Never shorter than the structure itself: a one-letter name would otherwise fail with
    // STATUS_INFO_LENGTH_MISMATCH.
    let len = (header + wide.len() * 2).max(size_of::<
        windows::Wdk::Storage::FileSystem::FILE_RENAME_INFORMATION,
    >());
    let mut buf = vec![0u64; len.div_ceil(8)];
    unsafe {
        let p = buf.as_mut_ptr() as *mut u8;
        let info = p as *mut windows::Wdk::Storage::FileSystem::FILE_RENAME_INFORMATION;
        // Flags 0: no replace (`FILE_RENAME_REPLACE_IF_EXISTS` off). The same bytes mean
        // `ReplaceIfExists = FALSE` for the older class below.
        (*info).Anonymous.Flags = 0;
        (*info).RootDirectory = dest_dir.0;
        (*info).FileNameLength = (wide.len() * 2) as u32;
        std::ptr::copy_nonoverlapping(wide.as_ptr() as *const u8, p.add(header), wide.len() * 2);
    }
    let set = |class| {
        let mut iosb = IO_STATUS_BLOCK::default();
        unsafe {
            NtSetInformationFile(
                item.0,
                &mut iosb,
                buf.as_ptr() as *const c_void,
                len as u32,
                class,
            )
        }
    };
    let mut st = set(FileRenameInformationEx);
    if st.0 == STATUS_INVALID_INFO_CLASS || st.0 == STATUS_INVALID_PARAMETER {
        st = set(FileRenameInformation);
    }
    if st.is_err() {
        return Err(FsError::from_nt(st));
    }
    Ok(())
}

// ----- creating -----

/// A security descriptor made from SDDL, freed on drop.
pub struct SecurityDescriptor(PSECURITY_DESCRIPTOR);

impl SecurityDescriptor {
    pub fn from_sddl(sddl: &str) -> Result<Self, FsError> {
        let mut sd = PSECURITY_DESCRIPTOR::default();
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                &HSTRING::from(sddl),
                SDDL_REVISION_1,
                &mut sd,
                None,
            )
        }
        .map_err(|e| FsError::Other(format!("SDDL: {}", e.message())))?;
        Ok(Self(sd))
    }
}

impl Drop for SecurityDescriptor {
    fn drop(&mut self) {
        unsafe {
            let _ = LocalFree(Some(HLOCAL(self.0 .0)));
        }
    }
}

/// Creates the folder `name` inside `parent` (failing if anything by that name exists) and
/// returns it open, held without delete sharing. The handle has `DELETE`, so the caller can
/// remove the folder through it; while it is open, any other open of the folder that does not
/// share delete (a [`hold_chain`] through it, for one) fails with `InUse`. `sd` replaces the inherited security (the
/// user's quarantine folder, S4); without it the folder inherits from `parent`.
pub fn create_dir_in(
    w: &DiskWrite,
    parent: &Handle,
    name: &OsStr,
    sd: Option<&SecurityDescriptor>,
) -> Result<Handle, FsError> {
    permit(w, parent)?;
    let wide = component(name)?;
    nt_open(
        Some(parent),
        &wide,
        FILE_READ_ATTRIBUTES
            | FILE_LIST_DIRECTORY
            | FILE_TRAVERSE
            | FILE_ADD_FILE
            | FILE_ADD_SUBDIRECTORY
            | READ_CONTROL
            | DELETE,
        SHARE_NO_DELETE,
        FILE_CREATE,
        FILE_DIRECTORY_FILE,
        sd,
    )
}

/// The owner and DACL of the object behind `h` as SDDL (`O:…D:…`); the handle needs
/// `READ_CONTROL` (chain folders and created folders have it).
pub fn security_sddl(h: &Handle) -> Result<String, FsError> {
    let info = OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
    let mut sd = PSECURITY_DESCRIPTOR::default();
    let rc = unsafe {
        GetSecurityInfo(
            h.0,
            SE_FILE_OBJECT,
            info,
            None,
            None,
            None,
            None,
            Some(&mut sd),
        )
    };
    if rc.is_err() {
        return Err(FsError::Other(format!("GetSecurityInfo {}", rc.0)));
    }
    let sd = SecurityDescriptor(sd);
    let mut s = PWSTR::null();
    let out = unsafe {
        ConvertSecurityDescriptorToStringSecurityDescriptorW(
            sd.0,
            SDDL_REVISION_1,
            info,
            &mut s,
            None,
        )
    }
    .map_err(|e| FsError::Other(e.message()))
    .and_then(|_| unsafe { s.to_string() }.map_err(|e| FsError::Other(e.to_string())));
    unsafe {
        let _ = LocalFree(Some(HLOCAL(s.0.cast())));
    }
    out
}

// ----- listing and deleting -----

#[derive(Debug, Clone)]
pub struct DirEntry {
    pub name: OsString,
    pub attributes: u32,
    pub size: u64,
}

impl DirEntry {
    pub fn is_dir(&self) -> bool {
        self.attributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0
    }
}

/// The entries of the folder behind `dir` (opened with `FILE_LIST_DIRECTORY`), without `.` and
/// `..`, read through the handle.
pub fn list(dir: &Handle) -> Result<Vec<DirEntry>, FsError> {
    let mut out = Vec::new();
    let mut buf = vec![0u64; 8192]; // 64 KiB, 8-byte aligned
    let mut class = FileFullDirectoryRestartInfo;
    loop {
        let r = unsafe {
            GetFileInformationByHandleEx(
                dir.0,
                class,
                buf.as_mut_ptr() as *mut c_void,
                (buf.len() * 8) as u32,
            )
        };
        class = FileFullDirectoryInfo;
        if let Err(e) = r {
            if e.code() == ERROR_NO_MORE_FILES.to_hresult() {
                return Ok(out);
            }
            return Err(FsError::from_win32(&e));
        }
        let base = buf.as_ptr() as *const u8;
        let mut off = 0usize;
        loop {
            let rec = unsafe { base.add(off) } as *const FILE_FULL_DIR_INFO;
            let r = unsafe { std::ptr::read_unaligned(rec) };
            let name_ptr = unsafe { std::ptr::addr_of!((*rec).FileName) } as *const u16;
            let n = r.FileNameLength as usize / 2;
            let wide: Vec<u16> = (0..n)
                .map(|i| unsafe { std::ptr::read_unaligned(name_ptr.add(i)) })
                .collect();
            if wide != [b'.' as u16] && wide != [b'.' as u16, b'.' as u16] {
                out.push(DirEntry {
                    name: OsString::from_wide(&wide),
                    attributes: r.FileAttributes,
                    size: r.EndOfFile.max(0) as u64,
                });
            }
            if r.NextEntryOffset == 0 {
                break;
            }
            off += r.NextEntryOffset as usize;
        }
    }
}

/// Deletes the object behind `h` (opened with `DELETE | FILE_WRITE_ATTRIBUTES`). POSIX
/// semantics, so the name is gone at once even if another handle with delete sharing is open,
/// ignoring the read-only attribute. Volumes without `FileDispositionInfoEx` get the read-only
/// attribute cleared and the classic disposition.
fn delete_handle(h: &Handle) -> Result<(), FsError> {
    let ex = FILE_DISPOSITION_INFO_EX {
        Flags: windows::Win32::Storage::FileSystem::FILE_DISPOSITION_INFO_EX_FLAGS(
            FILE_DISPOSITION_FLAG_DELETE.0
                | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS.0
                | FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE.0,
        ),
    };
    let r = unsafe {
        SetFileInformationByHandle(
            h.0,
            FileDispositionInfoEx,
            &ex as *const _ as *const c_void,
            size_of::<FILE_DISPOSITION_INFO_EX>() as u32,
        )
    };
    let Err(e) = r else {
        return Ok(());
    };
    let unsupported = [
        ERROR_INVALID_PARAMETER,
        ERROR_NOT_SUPPORTED,
        ERROR_INVALID_FUNCTION,
    ]
    .iter()
    .any(|w| e.code() == w.to_hresult());
    if !unsupported {
        return Err(FsError::from_win32(&e));
    }
    let i = info(h)?;
    if i.attributes & FILE_ATTRIBUTE_READONLY.0 != 0 {
        let basic = FILE_BASIC_INFO {
            FileAttributes: (i.attributes & !FILE_ATTRIBUTE_READONLY.0).max(0x80), // NORMAL
            ..Default::default()
        };
        unsafe {
            SetFileInformationByHandle(
                h.0,
                FileBasicInfo,
                &basic as *const _ as *const c_void,
                size_of::<FILE_BASIC_INFO>() as u32,
            )
        }
        .map_err(|e| FsError::from_win32(&e))?;
    }
    let classic = FILE_DISPOSITION_INFO { DeleteFile: true };
    unsafe {
        SetFileInformationByHandle(
            h.0,
            FileDispositionInfo,
            &classic as *const _ as *const c_void,
            size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    }
    .map_err(|e| FsError::from_win32(&e))
}

/// Opens `name` in `parent` to delete it. A folder (that is not a link) also gets
/// `FILE_LIST_DIRECTORY`; a file gets no data access, so a cloud file is never recalled (S8).
/// `dir_hint` is what the parent's listing said; if the entry changed kind since, the other
/// kind is tried.
fn open_for_delete(
    parent: &Handle,
    name: &OsStr,
    dir_hint: bool,
) -> Result<(Handle, Info), FsError> {
    let wide = component(name)?;
    let base = DELETE | FILE_READ_ATTRIBUTES | FILE_WRITE_ATTRIBUTES;
    let as_dir = || {
        nt_open_raw(
            Some(parent),
            &wide,
            base | FILE_LIST_DIRECTORY | READ_CONTROL,
            SHARE_ALL,
            FILE_OPEN,
            FILE_DIRECTORY_FILE,
            None,
        )
    };
    let as_file = || {
        nt_open_raw(
            Some(parent),
            &wide,
            base,
            SHARE_ALL,
            FILE_OPEN,
            FILE_NON_DIRECTORY_FILE,
            None,
        )
    };
    let h = if dir_hint {
        match as_dir() {
            Err(st) if st.0 == STATUS_NOT_A_DIRECTORY => as_file(),
            r => r,
        }
    } else {
        match as_file() {
            Err(st) if st.0 == STATUS_FILE_IS_A_DIRECTORY => as_dir(),
            r => r,
        }
    }
    .map_err(FsError::from_nt)?;
    let i = info(&h)?;
    Ok((h, i))
}

/// What a purge did. Failures do not stop it (S5); they are counted.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeleteReport {
    /// Files, links and folders removed.
    pub deleted: u64,
    /// Entries that could not be opened, listed or removed. A folder that stays only because
    /// something inside it stayed is not counted again: this is the receipt's failure count.
    pub failed: u64,
    /// Sizes of the files that remain, from their listing.
    pub remaining_bytes: u64,
    /// Folders that stayed without being opened or listed: what is inside them is not in
    /// `remaining_bytes`, which is then only a lower bound (M4 audit Q-3).
    pub unmeasured: u64,
    /// The first few failures: path relative to the item, and why.
    pub errors: Vec<(PathBuf, FsError)>,
}

const KEEP_ERRORS: usize = 10;

impl DeleteReport {
    fn fail(&mut self, rel: PathBuf, bytes: u64, e: FsError) {
        self.failed += 1;
        self.remaining_bytes += bytes;
        if self.errors.len() < KEEP_ERRORS {
            self.errors.push((rel, e));
        }
    }

    /// Nothing is left.
    pub fn complete(&self) -> bool {
        self.failed == 0
    }

    /// What is left, when it is known: `None` once a folder could not be looked into.
    pub fn left(&self) -> Option<u64> {
        (self.unmeasured == 0).then_some(self.remaining_bytes)
    }
}

struct Frame {
    handle: Handle,
    rel: PathBuf,
    todo: Vec<DirEntry>,
    /// Something inside stayed, so this folder will too.
    kept_inside: bool,
}

/// Marks the folder on top of `stack` as keeping something.
fn keep(stack: &mut [Frame]) {
    if let Some(f) = stack.last_mut() {
        f.kept_inside = true;
    }
}

/// Deletes `name` inside `parent` and everything below it, post-order, every entry opened
/// relative to its parent's handle. A link is deleted as a link and never entered (S1), so a
/// folder swapped for a junction while this runs cannot lead outside. `progress` gets the
/// running count of deleted entries.
///
/// `Err` only when the item itself cannot be opened (nothing was deleted); later failures go
/// into the report and the rest continues (S5).
pub fn delete_tree(
    w: &DiskWrite,
    parent: &Handle,
    name: &OsStr,
    progress: &mut dyn FnMut(u64),
) -> Result<DeleteReport, FsError> {
    permit(w, parent)?;
    let mut report = DeleteReport::default();
    let first = open_for_delete(parent, name, true)?;
    let mut stack: Vec<Frame> = Vec::new();
    let top_rel = PathBuf::from(name);
    match first {
        (h, i) if i.is_dir && !i.is_reparse() => match list(&h) {
            Ok(todo) => stack.push(Frame {
                handle: h,
                rel: top_rel,
                todo,
                kept_inside: false,
            }),
            Err(e) => {
                report.unmeasured += 1;
                report.fail(top_rel, 0, e);
            }
        },
        (h, i) => match delete_handle(&h) {
            Ok(()) => {
                report.deleted += 1;
                progress(report.deleted);
            }
            Err(e) => report.fail(top_rel, i.size, e),
        },
    }
    while let Some(frame) = stack.last_mut() {
        let Some(entry) = frame.todo.pop() else {
            let frame = stack.pop().expect("non-empty");
            match delete_handle(&frame.handle) {
                Ok(()) => {
                    report.deleted += 1;
                    progress(report.deleted);
                }
                Err(e) => {
                    if !frame.kept_inside {
                        report.fail(frame.rel, 0, e);
                    }
                    keep(&mut stack);
                }
            }
            continue;
        };
        let rel = frame.rel.join(&entry.name);
        let bytes = if entry.is_dir() { 0 } else { entry.size };
        let (h, i) = match open_for_delete(&frame.handle, &entry.name, entry.is_dir()) {
            Ok(x) => x,
            Err(e) => {
                if entry.is_dir() {
                    report.unmeasured += 1;
                }
                report.fail(rel, bytes, e);
                keep(&mut stack);
                continue;
            }
        };
        if i.is_dir && !i.is_reparse() {
            match list(&h) {
                Ok(todo) => stack.push(Frame {
                    handle: h,
                    rel,
                    todo,
                    kept_inside: false,
                }),
                Err(e) => {
                    report.unmeasured += 1;
                    report.fail(rel, 0, e);
                    keep(&mut stack);
                }
            }
            continue;
        }
        match delete_handle(&h) {
            Ok(()) => {
                report.deleted += 1;
                progress(report.deleted);
            }
            Err(e) => {
                report.fail(rel, i.size, e);
                keep(&mut stack);
            }
        }
    }
    Ok(report)
}

/// Deletes the empty folder `name` inside `parent` (an emptied quarantine container).
pub fn remove_empty_dir(w: &DiskWrite, parent: &Handle, name: &OsStr) -> Result<(), FsError> {
    permit(w, parent)?;
    let (h, i) = open_for_delete(parent, name, true)?;
    if !i.is_dir || i.is_reparse() {
        return Err(FsError::BadName(name.to_string_lossy().into_owned()));
    }
    if !list(&h)?.is_empty() {
        return Err(FsError::NotEmpty);
    }
    delete_handle(&h)
}

/// What is left inside the folder behind `dir` (opened to list): the sizes of the files from
/// their listing, and how many folders could not be opened or listed. Links are not entered.
pub fn tree_bytes(dir: &Handle) -> Result<(u64, u64), FsError> {
    struct Level {
        handle: Option<Handle>,
        todo: Vec<DirEntry>,
    }
    let mut bytes = 0u64;
    let mut unreadable = 0u64;
    let mut stack = vec![Level {
        handle: None,
        todo: list(dir)?,
    }];
    while let Some(level) = stack.last_mut() {
        let Some(entry) = level.todo.pop() else {
            stack.pop();
            continue;
        };
        if entry.attributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
            continue;
        }
        if !entry.is_dir() {
            bytes += entry.size;
            continue;
        }
        let parent = level.handle.as_ref().unwrap_or(dir);
        let opened = hold_dir_in(parent, &entry.name).and_then(|h| Ok((list(&h)?, h)));
        match opened {
            Ok((todo, h)) => stack.push(Level {
                handle: Some(h),
                todo,
            }),
            Err(_) => unreadable += 1,
        }
    }
    Ok((bytes, unreadable))
}

// ----- space -----

/// Free bytes on the volume of `path` (all of them, not the caller's quota), for receipts.
pub fn free_space(path: &Path) -> Result<u64, FsError> {
    let root = match path.components().next() {
        Some(Component::Prefix(p)) => match p.kind() {
            Prefix::Disk(l) | Prefix::VerbatimDisk(l) => format!(r"{}:\", l as char),
            _ => return Err(FsError::BadName(path.display().to_string())),
        },
        _ => return Err(FsError::BadName(path.display().to_string())),
    };
    let mut free = 0u64;
    let wide = HSTRING::from(root);
    unsafe { GetDiskFreeSpaceExW(PCWSTR(wide.as_ptr()), None, None, Some(&mut free)) }
        .map_err(|e| FsError::from_win32(&e))?;
    Ok(free)
}

#[cfg(test)]
#[path = "fsops_tests.rs"]
mod tests;
