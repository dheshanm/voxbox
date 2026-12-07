//! Where files come from: the disk, or files held in memory (the browser build, where the user drops files on the
//! page instead of naming paths).
//!
//! Everything voxbox reads (images, `.hdr`/`.img` pairs, JSON sidecars, `.bval`/`.bvec`, lookup tables, directory
//! listings) goes through these functions. They look in memory first, then on disk. Nothing is put in memory in the
//! terminal app, so there it is the disk as before.
//!
//! Files voxbox writes (snapshots) go to disk, or in the browser (`set_memory_only`) into memory, queued for the
//! host to hand to the user as downloads (`take_written`).
//!
//! In-memory files are keyed by absolute path (`/sub-01/anat/sub-01_T1w.nii.gz`); their directories are implied by
//! those paths, so a dropped folder keeps its layout and sidecars next to an image are found as on disk.

use std::collections::BTreeMap;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, RwLock};

static MEM: LazyLock<RwLock<BTreeMap<PathBuf, Arc<[u8]>>>> = LazyLock::new(Default::default);
static MEMORY_ONLY: AtomicBool = AtomicBool::new(false);
static WRITTEN: Mutex<Vec<(PathBuf, Arc<[u8]>)>> = Mutex::new(Vec::new());

fn mem() -> std::sync::RwLockReadGuard<'static, BTreeMap<PathBuf, Arc<[u8]>>> {
    MEM.read().unwrap_or_else(|e| e.into_inner())
}

/// Hold `data` as the file at `path` (replacing any file there).
pub fn insert(path: impl Into<PathBuf>, data: impl Into<Arc<[u8]>>) {
    MEM.write().unwrap_or_else(|e| e.into_inner()).insert(path.into(), data.into());
}

/// Forget the in-memory files under `dir` (all of them for `/`).
pub fn remove_under(dir: &Path) {
    MEM.write().unwrap_or_else(|e| e.into_inner()).retain(|p, _| !p.starts_with(dir));
}

/// Write files into memory instead of to disk (the browser, which has no disk).
pub fn set_memory_only(on: bool) {
    MEMORY_ONLY.store(on, Ordering::Relaxed);
}

/// Write `data` to `path`, making the directories it goes in; in memory only mode, into memory, and queued for
/// `take_written`.
pub fn write(path: &Path, data: Vec<u8>) -> io::Result<()> {
    if MEMORY_ONLY.load(Ordering::Relaxed) {
        let data: Arc<[u8]> = data.into();
        insert(path, data.clone());
        WRITTEN.lock().unwrap_or_else(|e| e.into_inner()).push((path.to_path_buf(), data));
        return Ok(());
    }
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, data)
}

/// The files written (in memory only mode) since the last call.
pub fn take_written() -> Vec<(PathBuf, Arc<[u8]>)> {
    std::mem::take(&mut *WRITTEN.lock().unwrap_or_else(|e| e.into_inner()))
}

/// A file or directory is there.
pub fn exists(p: &Path) -> bool {
    is_file(p) || mem_dir(p) || p.exists()
}

/// Whether any file is held in memory.
pub fn in_memory() -> bool {
    !mem().is_empty()
}

fn mem_dir(dir: &Path) -> bool {
    let m = mem();
    !m.is_empty() && m.keys().any(|p| p.starts_with(dir) && p != dir)
}

pub fn is_file(p: &Path) -> bool {
    mem().contains_key(p) || p.is_file()
}

pub fn is_dir(p: &Path) -> bool {
    mem_dir(p) || p.is_dir()
}

/// A file's size in bytes.
pub fn len(p: &Path) -> Option<u64> {
    if let Some(d) = mem().get(p) {
        return Some(d.len() as u64);
    }
    p.metadata().ok().map(|m| m.len())
}

/// A file's bytes, in memory or from disk.
pub fn open(p: &Path) -> io::Result<Box<dyn Read + Send>> {
    if let Some(d) = mem().get(p) {
        return Ok(Box::new(io::Cursor::new(Bytes(d.clone()))));
    }
    Ok(Box::new(std::fs::File::open(p)?))
}

pub fn read_to_string(p: &Path) -> io::Result<String> {
    let mut s = String::new();
    open(p)?.read_to_string(&mut s)?;
    Ok(s)
}

/// One entry of a directory: its path, and whether it is a directory (symlinks to directories count).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirEntry {
    pub path: PathBuf,
    pub is_dir: bool,
}

/// The entries of `dir`, unsorted: the in-memory ones if it is an in-memory directory, else the disk's.
pub fn read_dir(dir: &Path) -> io::Result<Vec<DirEntry>> {
    let m = mem();
    let mut out: Vec<DirEntry> = Vec::new();
    for p in m.keys() {
        let Ok(rest) = p.strip_prefix(dir) else { continue };
        let mut parts = rest.components();
        let Some(first) = parts.next() else { continue };
        let path = dir.join(first);
        let is_dir = parts.next().is_some();
        if out.last().is_none_or(|e| e.path != path) {
            out.push(DirEntry { path, is_dir });
        }
    }
    drop(m);
    if !out.is_empty() {
        return Ok(out);
    }
    // no disk to fall back on: the root is there (empty until files are dropped), anything else isn't
    if MEMORY_ONLY.load(Ordering::Relaxed) {
        return if dir == Path::new("/") {
            Ok(out)
        } else {
            Err(io::Error::new(io::ErrorKind::NotFound, "no such folder"))
        };
    }
    std::fs::read_dir(dir)?
        .flatten()
        .map(|e| {
            let path = e.path();
            let is_dir = match e.file_type() {
                Ok(t) if t.is_symlink() => path.is_dir(),
                Ok(t) => t.is_dir(),
                Err(_) => path.is_dir(),
            };
            Ok(DirEntry { path, is_dir })
        })
        .collect()
}

/// In-memory paths (files and their directories) matching a glob pattern; None when nothing is in memory (use the
/// disk).
pub fn glob(pattern: &str) -> Option<Result<Vec<PathBuf>, String>> {
    let m = mem();
    if m.is_empty() {
        return None;
    }
    let pat = match glob::Pattern::new(pattern) {
        Ok(p) => p,
        Err(e) => return Some(Err(e.msg.to_string())),
    };
    // as `glob::glob` matches on disk: `*` stays within a directory, `**` crosses them
    let opts = glob::MatchOptions { require_literal_separator: true, ..Default::default() };
    let mut out: Vec<PathBuf> = m
        .keys()
        .flat_map(|p| p.ancestors().filter(|a| !a.as_os_str().is_empty()))
        .filter(|p| pat.matches_path_with(p, opts))
        .map(Path::to_path_buf)
        .collect();
    out.sort();
    out.dedup();
    Some(Ok(out))
}

/// Shared bytes, readable through a `Cursor`.
struct Bytes(Arc<[u8]>);

impl AsRef<[u8]> for Bytes {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // one test: the in-memory table is shared by the whole process
    #[test]
    fn memory_files_and_their_directories() {
        let root = Path::new("/vfs-test");
        insert(root.join("sub-01/anat/a.nii"), b"abc".to_vec());
        insert(root.join("sub-01/anat/a.json"), b"{}".to_vec());
        insert(root.join("b.nii"), b"x".to_vec());
        assert!(is_file(&root.join("b.nii")));
        assert!(is_dir(&root.join("sub-01")));
        assert!(!is_file(&root.join("sub-01")));
        assert_eq!(len(&root.join("sub-01/anat/a.nii")), Some(3));
        assert_eq!(read_to_string(&root.join("sub-01/anat/a.json")).unwrap(), "{}");
        let mut top = read_dir(root).unwrap();
        top.sort_by(|a, b| a.path.cmp(&b.path));
        assert_eq!(
            top,
            vec![
                DirEntry { path: root.join("b.nii"), is_dir: false },
                DirEntry { path: root.join("sub-01"), is_dir: true },
            ]
        );
        let g = glob("/vfs-test/**/*.nii").unwrap().unwrap();
        assert_eq!(g, vec![root.join("b.nii"), root.join("sub-01/anat/a.nii")]);
        remove_under(root);
        assert!(!is_file(&root.join("b.nii")));
    }
}
