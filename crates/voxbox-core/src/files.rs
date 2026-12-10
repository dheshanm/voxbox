//! Turning what the user typed (files, directories, globs) into a list of images to open.
//!
//! Used for the command line and the file picker (`o`). A directory is searched recursively (hidden entries and
//! symlinked directories are skipped); a glob keeps only image files, and searches any directories it matches.

use std::path::{Path, PathBuf};

use crate::vfs;

/// Stop collecting after this many files (a typo like `/` should not walk the whole disk).
pub const MAX_FILES: usize = 20_000;

/// File names voxbox lists when searching directories and globs. (`.img` is left out: it is the data half of a
/// `.hdr` pair. A file named directly is always opened, whatever its name. DICOM files without an extension are
/// found by looking inside: see `walk`.)
pub fn is_image(p: &Path) -> bool {
    let name = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    [".nii", ".nii.gz", ".hdr", ".hdr.gz", ".mgz", ".mgh", ".nrrd", ".nhdr", ".mif", ".mif.gz", ".mih", ".dcm", ".ima"]
        .iter()
        .any(|e| name.ends_with(e))
}

/// Something voxbox can open: an image by its name, or a DICOM file by its content.
pub fn is_openable(p: &Path) -> bool {
    is_image(p) || crate::vol::dicom::is_dicom(p)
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

fn is_symlink(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.is_symlink())
}

fn hidden(p: &Path) -> bool {
    p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.'))
}

/// Images under `dir`, recursively, sorted per directory, at most `MAX_FILES` in `out`. A folder's DICOM files
/// (by extension, or without one and with the DICOM magic) are listed one per series.
fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = vfs::read_dir(dir) else { return };
    let mut entries: Vec<vfs::DirEntry> = rd.into_iter().filter(|e| !hidden(&e.path)).collect();
    entries.sort_by(|a, b| a.path.cmp(&b.path));
    let mut dicom = Vec::new();
    for e in entries {
        if out.len() >= MAX_FILES {
            return;
        }
        // symlinked directories are not followed (a link back up would loop)
        if e.is_dir {
            if !is_symlink(&e.path) {
                walk(&e.path, out);
            }
        } else if crate::vol::dicom::has_dicom_extension(&e.path) || crate::vol::dicom::maybe_dicom_name(&e.path) {
            dicom.push(e.path);
        } else if is_image(&e.path) && vfs::is_file(&e.path) {
            out.push(e.path);
        }
    }
    if !dicom.is_empty() {
        let room = MAX_FILES.saturating_sub(out.len());
        out.extend(crate::vol::dicom::one_per_series(&dicom).into_iter().take(room));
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
    if vfs::is_dir(&p) {
        walk(&p, &mut out);
        if out.is_empty() {
            return Err(format!("{arg}: no images in this directory"));
        }
    } else if vfs::is_file(&p) {
        out.push(p);
    } else if is_glob(arg) {
        let pattern = p.to_string_lossy();
        let paths: Vec<PathBuf> = match vfs::glob(&pattern) {
            Some(r) => r.map_err(|e| format!("{arg}: bad pattern ({e})"))?,
            None => glob::glob(&pattern).map_err(|e| format!("{arg}: bad pattern ({})", e.msg))?.flatten().collect(),
        };
        for m in paths {
            if out.len() >= MAX_FILES {
                break;
            }
            if vfs::is_dir(&m) {
                walk(&m, &mut out);
            } else if is_image(&m) {
                out.push(m);
            }
        }
        if out.is_empty() {
            return Err(format!("{arg}: no images match"));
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
    let rd = vfs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut out: Vec<Entry> = rd
        .into_iter()
        .map(|e| {
            let name = e.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            Entry { name, path: e.path, is_dir: e.is_dir }
        })
        .collect();
    out.sort_by_cached_key(|e| (!e.is_dir, e.name.to_lowercase(), e.name.clone()));
    Ok(out)
}
