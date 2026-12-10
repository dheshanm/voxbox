//! The files the server shares, and the names links give them.
//!
//! Two ways to share a folder, which can be mixed:
//!
//! - a *root* (`--root /data`): its files keep their own absolute paths (`/data/bids/sub-01/…`), so a path in a link
//!   is the path you would type on the server. `--root /` shares everything the server's user can read.
//! - a *mount* (`--mount bids=/data/bids`): its files are `/bids/sub-01/…`, and the folder's real place stays hidden.
//!   A mount's name wins over a root's folder of the same name.
//!
//! Folders above the roots (and `/`, which lists the mounts) are *virtual*: they list only the way down to what is
//! shared. Every path is resolved to its real file (symlinks followed) and must still be inside a root or its mount,
//! and outside the denied folders (`--deny`, `/etc` and the like by default). Hidden files and folders (`.ssh`,
//! `.env`, …) are neither listed nor served, unless `--allow-hidden`. What can't be served is "not found", as if it
//! weren't there.

use std::collections::{BTreeSet, VecDeque};
use std::io;
use std::path::{Component, Path, PathBuf};

use serde::Serialize;

/// Folders never served unless `--no-default-deny`: the system's (`/private/…` is where macOS keeps some).
pub const DEFAULT_DENY: &[&str] = &[
    "/proc",
    "/sys",
    "/dev",
    "/etc",
    "/root",
    "/boot",
    "/run",
    "/var/run",
    "/var/log",
    "/var/lib",
    "/var/spool",
    "/var/mail",
    "/var/backups",
    "/private/etc",
    "/private/var/log",
    "/private/var/db",
    "/private/var/root",
];

/// A recursive listing stops after this many entries (`truncated`).
pub const MAX_RECURSIVE: usize = 100_000;

/// What is shared, and how it is named.
#[derive(Debug, Clone, Default)]
pub struct Fs {
    /// Roots: the path as named (absolute, normalised) and where it really is (canonical).
    roots: Vec<(PathBuf, PathBuf)>,
    /// Mounts: name and where they really are (canonical).
    mounts: Vec<(String, PathBuf)>,
    /// Never served (canonical where they exist).
    deny: Vec<PathBuf>,
    hidden: bool,
}

/// Why a path can't be served.
#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    /// Not there, or not shared (the same answer, so nothing is learned about what isn't shared).
    NotFound,
    /// Not a path a link can name (relative, `..`, …).
    BadPath(String),
}

impl From<io::Error> for Error {
    fn from(_: io::Error) -> Self {
        Error::NotFound
    }
}

/// One entry of a listing.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub dir: bool,
    /// Bytes (0 for folders).
    pub size: u64,
}

/// A folder's entries, by the folder's name in links.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Listing {
    pub path: String,
    pub entries: Vec<Entry>,
    /// The DICOM series among its files (only for the folder a listing names, and only if it has any): the
    /// viewer's browser shows a row per series, and opens a series by these files without asking again.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub series: Option<Vec<SeriesInfo>>,
}

/// A DICOM series in a folder: its number (None without one), description and files (entry names).
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SeriesInfo {
    pub number: Option<i64>,
    pub description: String,
    pub files: Vec<String>,
}

/// What a path names.
#[derive(Debug, PartialEq, Eq)]
pub enum Place {
    /// A real file or folder: its real path.
    Real(PathBuf),
    /// A folder above the shared ones: its entries (folders on the way down).
    Virtual(Vec<String>),
}

impl Fs {
    /// Share `roots` (by their own paths) and `mounts` (`(name, folder)`); `deny` adds to the default denied folders
    /// (all of them if `default_deny`). Errors name a folder that isn't there or a name that can't be used.
    pub fn new(
        roots: &[PathBuf],
        mounts: &[(String, PathBuf)],
        deny: &[PathBuf],
        default_deny: bool,
        hidden: bool,
    ) -> Result<Fs, String> {
        let canon = |p: &Path| p.canonicalize().map_err(|e| format!("{}: {e}", p.display()));
        let mut fs = Fs { hidden, ..Fs::default() };
        for r in roots {
            if !r.is_absolute() {
                return Err(format!("--root {}: give an absolute path", r.display()));
            }
            fs.roots.push((normalize(r), canon(r)?));
        }
        for (name, dir) in mounts {
            if name.is_empty() || name.contains(['/', '\\']) || name.starts_with(['@', '.']) {
                return Err(format!("--mount {name}: a name has no `/` and doesn't start with `@` or `.`"));
            }
            if fs.mounts.iter().any(|(n, _)| n == name) {
                return Err(format!("--mount {name}: given twice"));
            }
            fs.mounts.push((name.clone(), canon(dir)?));
        }
        if fs.roots.is_empty() && fs.mounts.is_empty() {
            return Err("nothing to share: give --root DIR or --mount NAME=DIR".into());
        }
        let defaults = DEFAULT_DENY.iter().filter(|_| default_deny).map(PathBuf::from);
        for d in deny.iter().cloned().chain(defaults) {
            let d = d.canonicalize().unwrap_or(d);
            if !fs.deny.contains(&d) {
                fs.deny.push(d);
            }
        }
        Ok(fs)
    }

    /// Mount names, for the page.
    pub fn mount_names(&self) -> Vec<String> {
        self.mounts.iter().map(|(n, _)| n.clone()).collect()
    }

    /// Roots as named, for the page.
    pub fn root_names(&self) -> Vec<String> {
        self.roots.iter().map(|(n, _)| n.display().to_string()).collect()
    }

    /// Where the file browser starts: the first mount, else the first root.
    pub fn default_start(&self) -> String {
        match (self.mounts.first(), self.roots.first()) {
            (Some((name, _)), _) => format!("/{name}"),
            (None, Some((r, _))) => r.display().to_string(),
            (None, None) => "/".into(),
        }
    }

    /// What `path` (as a link names it) is.
    pub fn resolve(&self, path: &str) -> Result<Place, Error> {
        let p = self.check(path)?;
        let mut parts = p.components().skip(1);
        // a mount
        if let Some(Component::Normal(first)) = parts.next()
            && let Some((_, real)) = self.mounts.iter().find(|(n, _)| first == n.as_str())
        {
            let rest: PathBuf = parts.collect();
            self.visible(&rest)?;
            return self.real(&real.join(rest), std::slice::from_ref(real));
        }
        // under a root
        if let Some((name, _)) =
            self.roots.iter().filter(|(n, _)| p.starts_with(n)).max_by_key(|(n, _)| n.as_os_str().len())
        {
            self.visible(p.strip_prefix(name).unwrap_or(&p))?;
            let reals: Vec<PathBuf> = self.roots.iter().map(|(_, r)| r.clone()).collect();
            return self.real(&p, &reals);
        }
        // above roots, or `/` with mounts: the way down
        let mut next = BTreeSet::new();
        for (name, _) in &self.roots {
            if let Ok(rest) = name.strip_prefix(&p)
                && let Some(Component::Normal(c)) = rest.components().next()
            {
                next.insert(c.to_string_lossy().into_owned());
            }
        }
        if p == Path::new("/") {
            next.extend(self.mounts.iter().map(|(n, _)| n.clone()));
        }
        if next.is_empty() { Err(Error::NotFound) } else { Ok(Place::Virtual(next.into_iter().collect())) }
    }

    /// A real path, if it is inside one of `within` and not denied (symlinks followed).
    fn real(&self, p: &Path, within: &[PathBuf]) -> Result<Place, Error> {
        let c = p.canonicalize()?;
        let Some(w) = within.iter().filter(|w| c.starts_with(w)).max_by_key(|w| w.as_os_str().len()) else {
            return Err(Error::NotFound);
        };
        if self.deny.iter().any(|d| c.starts_with(d)) {
            return Err(Error::NotFound);
        }
        // where a symlink led: hidden there too counts
        self.visible(c.strip_prefix(w).unwrap_or(&c))?;
        Ok(Place::Real(c))
    }

    /// `rel` (a path below a shared folder) has no hidden part, unless hidden files are served.
    fn visible(&self, rel: &Path) -> Result<(), Error> {
        if !self.hidden && rel.components().any(|x| is_hidden(x.as_os_str())) {
            return Err(Error::NotFound);
        }
        Ok(())
    }

    /// `path` checked: absolute, nothing but names (no `..`). (Hidden parts are checked below the shared folder:
    /// `visible`.)
    fn check(&self, path: &str) -> Result<PathBuf, Error> {
        if !path.starts_with('/') || path.contains('\0') {
            return Err(Error::BadPath(format!("{path}: not an absolute path")));
        }
        let p = Path::new(path);
        for c in p.components() {
            match c {
                Component::RootDir | Component::Normal(_) => {}
                _ => return Err(Error::BadPath(format!("{path}: only names, no `.` or `..`"))),
            }
        }
        Ok(normalize(p))
    }

    /// The real file at `path`, and its size.
    pub fn file(&self, path: &str) -> Result<(PathBuf, u64), Error> {
        match self.resolve(path)? {
            Place::Real(r) => {
                let m = r.metadata()?;
                if m.is_file() { Ok((r, m.len())) } else { Err(Error::NotFound) }
            }
            Place::Virtual(_) => Err(Error::NotFound),
        }
    }

    /// The name a link gives the file or folder really at `real` (a path on this server's disk), if it is shared:
    /// its own path under a root, else `/NAME/…` under a mount. None if it isn't there, or isn't served.
    pub fn name_of(&self, real: &Path) -> Option<String> {
        let c = real.canonicalize().ok()?;
        // (`join` of nothing would add a `/`)
        let under = |top: PathBuf, r: &Path| {
            let rest = c.strip_prefix(r).ok()?;
            Some(if rest.as_os_str().is_empty() { top } else { top.join(rest) })
        };
        let in_roots = self.roots.iter().filter_map(|(name, r)| under(name.clone(), r));
        let in_mounts = self.mounts.iter().filter_map(|(name, r)| under(Path::new("/").join(name), r));
        in_roots
            .chain(in_mounts)
            .filter_map(|p| p.to_str().map(String::from))
            .find(|p| self.resolve(p).is_ok_and(|place| place == Place::Real(c.clone())))
    }

    /// The entries of the folder at `path`.
    pub fn list(&self, path: &str) -> Result<Vec<Entry>, Error> {
        match self.resolve(path)? {
            Place::Virtual(names) => Ok(names.into_iter().map(|name| Entry { name, dir: true, size: 0 }).collect()),
            Place::Real(dir) => {
                if !dir.is_dir() {
                    return Err(Error::NotFound);
                }
                let mut out = Vec::new();
                for e in std::fs::read_dir(&dir)?.flatten() {
                    let name = e.file_name();
                    if !self.hidden && is_hidden(&name) {
                        continue;
                    }
                    let full = dir.join(&name);
                    if self.deny.iter().any(|d| full.starts_with(d)) {
                        continue;
                    }
                    // symlinks: what they point to (a broken one is left out)
                    let Ok(m) = std::fs::metadata(&full) else { continue };
                    let dir = m.is_dir();
                    out.push(Entry {
                        name: name.to_string_lossy().into_owned(),
                        dir,
                        size: if dir { 0 } else { m.len() },
                    });
                }
                // `--root /` with mounts: they are in `/` too (and hide a folder of the same name)
                if path == "/" {
                    out.retain(|e| !self.mounts.iter().any(|(n, _)| *n == e.name));
                    out.extend(self.mounts.iter().map(|(n, _)| Entry { name: n.clone(), dir: true, size: 0 }));
                }
                out.sort_by(|a, b| a.name.cmp(&b.name));
                Ok(out)
            }
        }
    }

    /// Listings for the page: the folder at `path` (or the folder holding the file there) and up to `ancestors`
    /// folders above it, plus, with `recursive`, every folder below it (not through symlinked folders), until
    /// [`MAX_RECURSIVE`] entries. Also whether `path` is a file, and whether the recursive listing stopped early.
    /// The DICOM series among the files of the folder `dir` (as links name it) holding `entries`; None if there are
    /// none. Read from the start of each file's header, on several threads, and remembered while the folder is
    /// unchanged (`vol::dicom::series_in`).
    fn series_of(&self, dir: &str, entries: &[Entry]) -> Option<Vec<SeriesInfo>> {
        let Ok(Place::Real(real)) = self.resolve(dir) else { return None };
        let files: Vec<PathBuf> = entries.iter().filter(|e| !e.dir).map(|e| real.join(&e.name)).collect();
        let groups = voxbox_core::vol::dicom::series_in(&real, &files);
        let name = |p: &PathBuf| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        (!groups.is_empty()).then(|| {
            groups
                .iter()
                .map(|g| SeriesInfo {
                    number: (g.number != i64::MAX).then_some(g.number),
                    description: g.description.clone(),
                    files: g.files.iter().map(name).collect(),
                })
                .collect()
        })
    }

    pub fn listings(&self, path: &str, ancestors: usize, recursive: bool) -> Result<(bool, Vec<Listing>, bool), Error> {
        let p = self.check(path)?;
        let is_file = matches!(self.resolve(path)?, Place::Real(r) if r.is_file());
        let dir = if is_file { p.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("/")) } else { p };
        let mut out = Vec::new();
        let mut truncated = false;
        let name = |d: &Path| d.display().to_string();
        // the folder, and with `recursive` the ones below it
        let mut queue = VecDeque::from([dir.clone()]);
        let mut count = 0;
        while let Some(d) = queue.pop_front() {
            let entries = match self.list(&name(&d)) {
                Ok(e) => e,
                Err(e) if d == dir => return Err(e),
                Err(_) => continue,
            };
            count += entries.len();
            if recursive && let Ok(Place::Real(here)) = self.resolve(&name(&d)) {
                for e in entries.iter().filter(|e| e.dir) {
                    let sub = d.join(&e.name);
                    // not through symlinked folders (a link back up would loop): a real folder is right inside its
                    // parent's real folder
                    if let Ok(Place::Real(r)) = self.resolve(&name(&sub))
                        && r.parent() == Some(here.as_path())
                    {
                        queue.push_back(sub);
                    }
                }
            }
            let series = if d == dir { self.series_of(&name(&d), &entries) } else { None };
            out.push(Listing { path: name(&d), entries, series });
            if count >= MAX_RECURSIVE {
                truncated = !queue.is_empty();
                break;
            }
        }
        // the folders above (those that can be listed)
        for a in dir.ancestors().skip(1).take(ancestors) {
            if let Ok(entries) = self.list(&name(a)) {
                out.push(Listing { path: name(a), entries, series: None });
            }
        }
        Ok((is_file, out, truncated))
    }
}

fn is_hidden(name: &std::ffi::OsStr) -> bool {
    name.to_string_lossy().starts_with('.')
}

/// `p` with `.` dropped and `..` taken back by name.
fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// data/bids/sub-01/anat/{t1.nii.gz, t1.json}, data/.secret, data/link-out → outside, outside/x.nii
    fn tree() -> (tempfile::TempDir, PathBuf) {
        // not `.tmp…`: under `--root /` a hidden folder isn't served
        let t = tempfile::Builder::new().prefix("vbx").tempdir().unwrap();
        let base = t.path().canonicalize().unwrap();
        let anat = base.join("data/bids/sub-01/anat");
        std::fs::create_dir_all(&anat).unwrap();
        std::fs::write(anat.join("t1.nii.gz"), b"12345").unwrap();
        std::fs::write(anat.join("t1.json"), b"{}").unwrap();
        std::fs::write(base.join("data/.secret"), b"x").unwrap();
        std::fs::create_dir_all(base.join("outside")).unwrap();
        std::fs::write(base.join("outside/x.nii"), b"x").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(base.join("outside"), base.join("data/link-out")).unwrap();
        (t, base)
    }

    #[test]
    fn roots_keep_their_paths_and_mounts_their_names() {
        let (_t, base) = tree();
        let data = base.join("data");
        let fs = Fs::new(std::slice::from_ref(&data), &[("bids".into(), data.join("bids"))], &[], true, false).unwrap();
        let t1 = data.join("bids/sub-01/anat/t1.nii.gz");
        assert_eq!(fs.file(t1.to_str().unwrap()).unwrap(), (t1.clone(), 5));
        assert_eq!(fs.file("/bids/sub-01/anat/t1.nii.gz").unwrap(), (t1, 5));
        // `/` lists the way down to the root and the mounts
        let top = fs.list("/").unwrap();
        let names: Vec<&str> = top.iter().map(|e| e.name.as_str()).collect();
        assert!(names.contains(&"bids") && names.len() == 2, "{names:?}");
        // hidden files: neither listed nor served
        let listed = fs.list(data.to_str().unwrap()).unwrap();
        assert!(listed.iter().all(|e| !e.name.starts_with('.')), "{listed:?}");
        assert_eq!(fs.file(&format!("{}/.secret", data.display())), Err(Error::NotFound));
    }

    #[test]
    fn nothing_outside_is_served() {
        let (_t, base) = tree();
        let data = base.join("data");
        let fs = Fs::new(&[], &[("d".into(), data.clone())], &[], true, false).unwrap();
        assert!(matches!(fs.file("/d/../outside/x.nii"), Err(Error::BadPath(_))));
        assert!(matches!(fs.file("d/bids"), Err(Error::BadPath(_))));
        // a symlink out of the mount
        assert_eq!(fs.file("/d/link-out/x.nii"), Err(Error::NotFound));
        // the real path of a mounted file isn't a name here
        assert_eq!(fs.file(&format!("{}/bids/sub-01/anat/t1.nii.gz", data.display())), Err(Error::NotFound));
        assert_eq!(fs.file("/nope/x"), Err(Error::NotFound));
        // denied folders, even under `--root /`
        let all = Fs::new(&[PathBuf::from("/")], &[], &[data.join("bids/sub-01")], true, false).unwrap();
        assert_eq!(all.file("/etc/hosts"), Err(Error::NotFound));
        assert_eq!(all.file(&format!("{}/bids/sub-01/anat/t1.nii.gz", data.display())), Err(Error::NotFound));
        assert!(all.file(&format!("{}/outside/x.nii", base.display())).is_ok());
        // mounts show in `/` beside the real root's folders
        let both = Fs::new(&[PathBuf::from("/")], &[("d".into(), data)], &[], true, false).unwrap();
        assert!(both.list("/").unwrap().iter().any(|e| e.name == "d" && e.dir));
    }

    #[test]
    fn a_real_path_is_named_as_links_name_it() {
        let (_t, base) = tree();
        let data = base.join("data");
        let t1 = data.join("bids/sub-01/anat/t1.nii.gz");
        // under a root: its own path; under a mount: the mount's name
        let root = Fs::new(std::slice::from_ref(&data), &[], &[], true, false).unwrap();
        assert_eq!(root.name_of(&t1).as_deref(), t1.to_str());
        let mount = Fs::new(&[], &[("d".into(), data.clone())], &[], true, false).unwrap();
        assert_eq!(mount.name_of(&t1).as_deref(), Some("/d/bids/sub-01/anat/t1.nii.gz"));
        assert_eq!(mount.name_of(&data).as_deref(), Some("/d"));
        // not shared: outside, hidden, denied, or not there
        assert_eq!(mount.name_of(&base.join("outside/x.nii")), None);
        assert_eq!(mount.name_of(&data.join(".secret")), None);
        assert_eq!(mount.name_of(&data.join("nope.txt")), None);
        let denied = Fs::new(&[], &[("d".into(), data.clone())], &[data.join("bids")], true, false).unwrap();
        assert_eq!(denied.name_of(&t1), None);
    }

    #[test]
    fn listings_with_ancestors_and_below() {
        let (_t, base) = tree();
        let data = base.join("data");
        let fs = Fs::new(&[], &[("d".into(), data)], &[], true, false).unwrap();
        // a file: its folder and two above
        let (file, l, more) = fs.listings("/d/bids/sub-01/anat/t1.nii.gz", 2, false).unwrap();
        assert!(file && !more);
        let paths: Vec<&str> = l.iter().map(|x| x.path.as_str()).collect();
        assert_eq!(paths, ["/d/bids/sub-01/anat", "/d/bids/sub-01", "/d/bids"]);
        assert_eq!(l[0].entries[1], Entry { name: "t1.nii.gz".into(), dir: false, size: 5 });
        // a folder, everything below it, not through the symlink
        let (file, l, _) = fs.listings("/d", 0, true).unwrap();
        assert!(!file);
        let paths: Vec<&str> = l.iter().map(|x| x.path.as_str()).collect();
        assert_eq!(paths, ["/d", "/d/bids", "/d/bids/sub-01", "/d/bids/sub-01/anat"]);
        assert_eq!(fs.listings("/d/missing", 0, false).unwrap_err(), Error::NotFound);
    }
}
