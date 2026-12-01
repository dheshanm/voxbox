//! Turning what the user typed (files, directories, globs) into a list of images to open.
//!
//! Used for the command line and the file picker (`o`). A directory is searched recursively (hidden entries and
//! symlinked directories are skipped); a glob keeps only image files, and searches any directories it matches.

use std::path::{Path, PathBuf};

/// Stop collecting after this many files (a typo like `/` should not walk the whole disk).
pub const MAX_FILES: usize = 20_000;

/// File names voxbox lists when searching directories and globs. (`.img` is left out: it is the data half of a
/// `.hdr` pair. A file named directly is always opened, whatever its name.)
pub fn is_image(p: &Path) -> bool {
    let name = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    [".nii", ".nii.gz", ".hdr", ".hdr.gz", ".mgz", ".mgh"].iter().any(|e| name.ends_with(e))
}

/// Colour tables (lookup tables) a labels layer can use: FreeSurfer `.txt` / `.ctbl`, FSLeyes `.lut`.
pub fn is_table(p: &Path) -> bool {
    let name = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    [".txt", ".lut", ".ctbl"].iter().any(|e| name.ends_with(e))
}

/// `true` if `s` uses glob syntax.
pub fn is_glob(s: &str) -> bool {
    s.contains(['*', '?', '['])
}

/// `~` and `~/…` → the home directory.
pub fn tilde(s: &str) -> PathBuf {
    match (s.strip_prefix('~'), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) if rest.is_empty() || rest.starts_with('/') => {
            PathBuf::from(home).join(rest.trim_start_matches('/'))
        }
        _ => PathBuf::from(s),
    }
}

fn hidden(p: &Path) -> bool {
    p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.'))
}

/// Images under `dir`, recursively, sorted per directory, at most `MAX_FILES` in `out`.
fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| !hidden(p)).collect();
    entries.sort();
    for p in entries {
        if out.len() >= MAX_FILES {
            return;
        }
        let Ok(meta) = std::fs::symlink_metadata(&p) else { continue };
        if meta.is_dir() {
            walk(&p, out);
        } else if is_image(&p) && p.is_file() {
            out.push(p);
        }
    }
}

/// One argument: an existing file (as is), a directory (searched) or a glob. Errors say why nothing matched.
pub fn expand(arg: &str) -> Result<Vec<PathBuf>, String> {
    let arg = arg.trim();
    if arg.is_empty() {
        return Err("nothing to open".into());
    }
    let p = tilde(arg);
    let mut out = Vec::new();
    if p.is_dir() {
        walk(&p, &mut out);
        if out.is_empty() {
            return Err(format!("{arg}: no NIfTI files in this directory"));
        }
    } else if p.is_file() {
        out.push(p);
    } else if is_glob(arg) {
        let pattern = p.to_string_lossy();
        let paths = glob::glob(&pattern).map_err(|e| format!("{arg}: bad pattern ({})", e.msg))?;
        for m in paths.flatten() {
            if out.len() >= MAX_FILES {
                break;
            }
            if m.is_dir() {
                walk(&m, &mut out);
            } else if is_image(&m) {
                out.push(m);
            }
        }
        if out.is_empty() {
            return Err(format!("{arg}: no NIfTI files match"));
        }
    } else {
        return Err(format!("{arg}: no such file"));
    }
    Ok(out)
}

/// Every argument in turn, without duplicates (first occurrence kept); errors for those that matched nothing.
pub fn expand_all<S: AsRef<str>>(args: &[S]) -> (Vec<PathBuf>, Vec<String>) {
    let mut files: Vec<PathBuf> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut errors = Vec::new();
    for a in args {
        match expand(a.as_ref()) {
            Ok(v) => files.extend(v.into_iter().filter(|f| seen.insert(f.clone()))),
            Err(e) => errors.push(e),
        }
    }
    (files, errors)
}

/// One entry of a directory, as the file browser lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    /// A directory, or a symlink to one.
    pub is_dir: bool,
}

impl Entry {
    pub fn hidden(&self) -> bool {
        self.name.starts_with('.')
    }
}

/// The entries of one directory (not recursive), hidden ones included: directories first, then files, each sorted by
/// name ignoring case. Only symlinks are followed (to tell a linked directory from a file), so a large directory on a
/// slow disk costs one directory read and no per-file metadata.
pub fn list_dir(dir: &Path) -> Result<Vec<Entry>, String> {
    let rd = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut out: Vec<Entry> = rd
        .flatten()
        .map(|e| {
            let path = e.path();
            let is_dir = match e.file_type() {
                Ok(t) if t.is_symlink() => path.is_dir(),
                Ok(t) => t.is_dir(),
                Err(_) => path.is_dir(),
            };
            Entry { name: e.file_name().to_string_lossy().into_owned(), path, is_dir }
        })
        .collect();
    out.sort_by_cached_key(|e| (!e.is_dir, e.name.to_lowercase(), e.name.clone()));
    Ok(out)
}
