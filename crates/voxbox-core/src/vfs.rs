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
//! A file can also be held only by name and size until it is needed (`insert_lazy`): the browser keeps large images
//! as the page's own file handles, and reads (and decompresses) one when it is opened, in a worker, then hands its
//! bytes over (`insert`) and takes them back once parsed (`unload`). Until then it is listed, paired and sized like
//! any other file, but can't be opened.
//!
//! In-memory files are keyed by absolute path (`/sub-01/anat/sub-01_T1w.nii.gz`); their directories are implied by
//! those paths, so a dropped folder keeps its layout and sidecars next to an image are found as on disk.
//!
//! Some paths are *remote* (`set_remote`): the browser fills them in from a server (`voxbox-server`) or a URL, one
//! directory at a time and only when asked. A directory can be held on its own (`insert_dir`), listed or not yet, so
//! empty and not-yet-listed folders show. Reading the entries of a remote directory that isn't listed yet fails with
//! `ErrorKind::WouldBlock` ([`NOT_LISTED`]): the host lists it, then asks again. `source_of` turns a path back into
//! what a shared link names (`/data/x.nii.gz` on the server, `https://host/x.nii.gz`).

use std::collections::BTreeMap;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, RwLock};

/// An in-memory file: its bytes, or only its size until the host reads it; or a directory.
#[derive(Clone)]
enum Held {
    /// (A `Vec` as given: turning it into an `Arc<[u8]>` would copy it, hundreds of MB for a large image.)
    Bytes(Arc<Vec<u8>>),
    Lazy(u64),
    /// A directory held on its own (it may be empty); `listed`: all its entries are held.
    Dir {
        listed: bool,
    },
}

static MEM: LazyLock<RwLock<BTreeMap<PathBuf, Held>>> = LazyLock::new(Default::default);
static MEMORY_ONLY: AtomicBool = AtomicBool::new(false);
static WRITTEN: Mutex<Vec<(PathBuf, Arc<[u8]>)>> = Mutex::new(Vec::new());
/// Path prefixes and whether what is under them is remote; the longest prefix that matches decides.
static REMOTE: RwLock<Vec<(PathBuf, bool)>> = RwLock::new(Vec::new());

/// The error message of reading a remote directory that isn't listed yet (with `ErrorKind::WouldBlock`).
pub const NOT_LISTED: &str = "not listed yet";

/// Where links to `https://` and `http://` files live among the paths: `/@https/host/path`.
pub const URL_ROOTS: [(&str, &str); 2] = [("/@https/", "https://"), ("/@http/", "http://")];

fn mem() -> std::sync::RwLockReadGuard<'static, BTreeMap<PathBuf, Held>> {
    MEM.read().unwrap_or_else(|e| e.into_inner())
}

fn mem_mut() -> std::sync::RwLockWriteGuard<'static, BTreeMap<PathBuf, Held>> {
    MEM.write().unwrap_or_else(|e| e.into_inner())
}

/// Hold `data` as the file at `path` (replacing any file there, or giving a lazy one its bytes).
pub fn insert(path: impl Into<PathBuf>, data: Vec<u8>) {
    mem_mut().insert(path.into(), Held::Bytes(Arc::new(data)));
}

/// Hold the file at `path` by name and size only, until the host reads it (`insert`).
pub fn insert_lazy(path: impl Into<PathBuf>, len: u64) {
    mem_mut().insert(path.into(), Held::Lazy(len));
}

/// Hold a directory (and, unless held already, its parents, unlisted); `listed`: all its entries are held now.
pub fn insert_dir(path: impl Into<PathBuf>, listed: bool) {
    let path = path.into();
    let mut m = mem_mut();
    for a in path.ancestors().skip(1).filter(|a| !a.as_os_str().is_empty()) {
        m.entry(a.to_path_buf()).or_insert(Held::Dir { listed: false });
    }
    match m.get_mut(&path) {
        Some(Held::Dir { listed: l }) => *l |= listed,
        _ => {
            m.insert(path, Held::Dir { listed });
        }
    }
}

/// Whether the directory at `path` is held with all its entries.
pub fn is_listed(path: &Path) -> bool {
    matches!(mem().get(path), Some(Held::Dir { listed: true }))
}

/// Say whether the paths under `prefix` are remote (filled in by the host when asked) or not (`false` carves out a
/// part of a remote tree, such as the files the user dropped).
pub fn set_remote(prefix: impl Into<PathBuf>, remote: bool) {
    let prefix = prefix.into();
    let mut r = REMOTE.write().unwrap_or_else(|e| e.into_inner());
    r.retain(|(p, _)| *p != prefix);
    r.push((prefix, remote));
}

/// Whether `path` is under a remote prefix (and not under a part carved out of it). `https://` and `http://` paths
/// (`URL_ROOTS`) always are.
pub fn is_remote(path: &Path) -> bool {
    if URL_ROOTS.iter().any(|(root, _)| path.starts_with(root)) {
        return true;
    }
    let r = REMOTE.read().unwrap_or_else(|e| e.into_inner());
    r.iter()
        .filter(|(p, _)| path.starts_with(p))
        .max_by_key(|(p, _)| p.components().count())
        .is_some_and(|(_, remote)| *remote)
}

/// A remote path that isn't known yet: neither it nor its directory has been listed.
pub fn unknown(path: &Path) -> bool {
    is_remote(path) && !mem().contains_key(path) && !path.parent().is_some_and(is_listed)
}

/// What a shared link names for `path`: a URL for `/@https/…`, the path itself for other remote paths (the server's
/// own), None for files that are only in this browser (dropped ones) or only on this computer.
pub fn source_of(path: &Path) -> Option<String> {
    let s = path.to_str()?;
    for (root, scheme) in URL_ROOTS {
        if let Some(rest) = s.strip_prefix(root) {
            return Some(format!("{scheme}{rest}"));
        }
    }
    is_remote(path).then(|| s.to_string())
}

/// The path a shared link's source names: `https://host/x` → `/@https/host/x`; a server path as it is (with a `/`
/// in front if it has none: `bids/x` → `/bids/x`).
pub fn path_of_source(source: &str) -> PathBuf {
    for (root, scheme) in URL_ROOTS {
        if let Some(rest) = source.strip_prefix(scheme) {
            return PathBuf::from(format!("{root}{rest}"));
        }
    }
    if source.starts_with('/') { PathBuf::from(source) } else { PathBuf::from(format!("/{source}")) }
}

/// A file a remote listing names: held by size (`insert_lazy`), unless its bytes are held already (a listing never
/// takes them away from a load that is about to parse them).
pub fn insert_listed(path: impl Into<PathBuf>, len: u64) {
    let path = path.into();
    let mut m = mem_mut();
    if !matches!(m.get(&path), Some(Held::Bytes(_))) {
        m.insert(path, Held::Lazy(len));
    }
}

/// Whether the file at `path` is held without its bytes (it must be read before it can be opened).
pub fn is_lazy(path: &Path) -> bool {
    matches!(mem().get(path), Some(Held::Lazy(_)))
}

/// Let go of the bytes of the file at `path` (once parsed), keeping it by name and `len` (its size as first held:
/// the compressed size, for progress), to be read again when needed.
pub fn unload(path: &Path, len: u64) {
    if let Some(h) = mem_mut().get_mut(path) {
        *h = Held::Lazy(len);
    }
}

/// Forget the in-memory files under `dir` (all of them for `/`).
pub fn remove_under(dir: &Path) {
    mem_mut().retain(|p, _| !p.starts_with(dir));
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
        insert(path, data.to_vec());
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
    if m.is_empty() {
        return false;
    }
    // paths sort by component, so whatever is under `dir` comes straight after it
    matches!(m.get(dir), Some(Held::Dir { .. }))
        || m.range(dir.to_path_buf()..).find(|(p, _)| *p != dir).is_some_and(|(p, _)| p.starts_with(dir))
}

pub fn is_file(p: &Path) -> bool {
    match mem().get(p) {
        Some(Held::Dir { .. }) => false,
        Some(_) => true,
        None => p.is_file(),
    }
}

pub fn is_dir(p: &Path) -> bool {
    mem_dir(p) || p.is_dir()
}

/// A file's size in bytes.
pub fn len(p: &Path) -> Option<u64> {
    match mem().get(p) {
        Some(Held::Bytes(d)) => return Some(d.len() as u64),
        Some(Held::Lazy(n)) => return Some(*n),
        Some(Held::Dir { .. }) => return None,
        None => {}
    }
    p.metadata().ok().map(|m| m.len())
}

/// A file's bytes, in memory or from disk.
pub fn open(p: &Path) -> io::Result<Box<dyn Read + Send>> {
    match mem().get(p) {
        Some(Held::Bytes(d)) => return Ok(Box::new(io::Cursor::new(Bytes(d.clone())))),
        Some(Held::Lazy(_)) => return Err(io::Error::other("not read yet")),
        Some(Held::Dir { .. }) => return Err(io::Error::other("a folder")),
        None => {}
    }
    // no disk to fall back on (the browser): say so, rather than the platform's "not supported"
    if MEMORY_ONLY.load(Ordering::Relaxed) {
        return Err(io::Error::new(io::ErrorKind::NotFound, "not found (the page wasn't given this file)"));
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

/// The entries of `dir`, unsorted: the in-memory ones if it is an in-memory directory, else the disk's. A remote
/// directory not listed yet is an error of kind `WouldBlock` ([`NOT_LISTED`]).
pub fn read_dir(dir: &Path) -> io::Result<Vec<DirEntry>> {
    let m = mem();
    let held = m.get(dir).cloned();
    let mut out: Vec<DirEntry> = Vec::new();
    for (p, h) in m.range(dir.to_path_buf()..) {
        let Ok(rest) = p.strip_prefix(dir) else { break };
        let mut parts = rest.components();
        let Some(first) = parts.next() else { continue };
        let path = dir.join(first);
        let is_dir = parts.next().is_some() || matches!(h, Held::Dir { .. });
        match out.last_mut() {
            Some(e) if e.path == path => e.is_dir |= is_dir,
            _ => out.push(DirEntry { path, is_dir }),
        }
    }
    drop(m);
    if is_remote(dir) && !matches!(held, Some(Held::Dir { listed: true })) {
        return Err(io::Error::new(io::ErrorKind::WouldBlock, NOT_LISTED));
    }
    if !out.is_empty() || matches!(held, Some(Held::Dir { .. })) {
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
struct Bytes(Arc<Vec<u8>>);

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
        // a file held by size only: listed and sized, but not readable until its bytes come
        let big = root.join("sub-01/dwi/big.nii.gz");
        insert_lazy(&big, 1000);
        assert!(is_file(&big) && is_lazy(&big) && is_dir(&root.join("sub-01/dwi")));
        assert_eq!(len(&big), Some(1000));
        assert!(open(&big).is_err());
        insert(&big, b"decompressed".to_vec());
        assert!(!is_lazy(&big));
        assert_eq!(read_to_string(&big).unwrap(), "decompressed");
        unload(&big, 1000);
        assert!(is_lazy(&big) && open(&big).is_err());
        assert_eq!(len(&big), Some(1000), "its first size again (progress counts the compressed bytes)");
        remove_under(root);
        assert!(!is_file(&root.join("b.nii")));
    }

    #[test]
    fn remote_directories_are_listed_when_asked() {
        // (its own prefix: the table is shared with the test above)
        let root = Path::new("/vfs-remote");
        set_remote(root, true);
        set_remote(root.join("dropped"), false);
        assert!(is_remote(&root.join("a/b.nii")) && !is_remote(&root.join("dropped/c.nii")));
        assert!(is_remote(Path::new("/@https/host/x.nii.gz")) && !is_remote(Path::new("/elsewhere")));

        // nothing known yet: the root must be listed first
        let e = read_dir(root).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::WouldBlock);
        assert!(unknown(&root.join("sub-01/anat/t1.nii.gz")));

        // the host lists it: an empty folder, a folder not listed yet, a file
        insert_dir(root.join("empty"), true);
        insert_dir(root.join("sub-01"), false);
        insert_lazy(root.join("t1.nii.gz"), 10);
        insert_dir(root, true);
        // listed again while its bytes are held (a load about to parse them): they stay
        insert(root.join("t1.nii.gz"), b"x".to_vec());
        insert_listed(root.join("t1.nii.gz"), 10);
        assert!(!is_lazy(&root.join("t1.nii.gz")));
        unload(&root.join("t1.nii.gz"), 10);
        let mut top = read_dir(root).unwrap();
        top.sort_by(|a, b| a.path.cmp(&b.path));
        assert_eq!(
            top,
            vec![
                DirEntry { path: root.join("empty"), is_dir: true },
                DirEntry { path: root.join("sub-01"), is_dir: true },
                DirEntry { path: root.join("t1.nii.gz"), is_dir: false },
            ]
        );
        assert!(is_dir(&root.join("empty")) && !is_file(&root.join("empty")));
        assert_eq!(read_dir(&root.join("empty")).unwrap(), vec![]);
        assert_eq!(read_dir(&root.join("sub-01")).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert!(!unknown(&root.join("t1.nii.gz")) && !unknown(&root.join("missing.nii")), "its folder is listed");

        // links name the server's path, or the URL
        assert_eq!(source_of(&root.join("t1.nii.gz")).as_deref(), Some("/vfs-remote/t1.nii.gz"));
        assert_eq!(source_of(&root.join("dropped/c.nii")), None);
        assert_eq!(source_of(Path::new("/@https/h.org/d/x.nii.gz")).as_deref(), Some("https://h.org/d/x.nii.gz"));
        assert_eq!(path_of_source("https://h.org/d/x.nii.gz"), Path::new("/@https/h.org/d/x.nii.gz"));
        assert_eq!(path_of_source("bids/x.nii"), Path::new("/bids/x.nii"));
        assert_eq!(path_of_source("/data/x.nii"), Path::new("/data/x.nii"));
        remove_under(root);
    }
}
