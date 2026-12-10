//! JSON sidecars: `sub-01_task-rest_bold.nii.gz` → `sub-01_task-rest_bold.json`, plus BIDS inheritance.
//!
//! Under the BIDS inheritance principle, a sidecar higher up (e.g. `task-rest_bold.json` at the dataset root) applies
//! to every image below it whose name has the same suffix and contains all of its entities. Deeper or more specific
//! files override keys from more general ones. voxbox only looks upward as far as the dataset root (the directory
//! with `dataset_description.json`, at most a few levels). Without a dataset root it only reads the image's own
//! directory, so unrelated JSON files elsewhere are never mixed in.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

/// How far above the image to look for the dataset root (sub/ses/datatype plus slack).
const MAX_UP: usize = 5;

#[derive(Debug, Clone, Default)]
pub struct Sidecar {
    /// Merged key/values, in file order (general files first, specific keys overriding in place).
    pub fields: Map<String, Value>,
    /// Files that contributed, most general first.
    pub sources: Vec<PathBuf>,
    /// For each key, the index in `sources` of the file it came from.
    pub origin: Vec<usize>,
    /// Sidecar files that matched but could not be read or parsed.
    pub errors: Vec<String>,
}

/// File name without the image extension (`.nii`, `.nii.gz`, `.hdr`, `.img`, `.mgz`, `.mgh`, `.nrrd`, `.nhdr`,
/// `.mif`, `.mif.gz`, `.mih`, any case).
pub fn stem(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_string_lossy().to_string();
    let lower = name.to_lowercase();
    let lower = lower.strip_suffix(".gz").unwrap_or(&lower);
    [".nii", ".hdr", ".img", ".mgz", ".mgh", ".nrrd", ".nhdr", ".mif", ".mih"]
        .iter()
        .find(|e| lower.ends_with(*e))
        .map(|e| name[..lower.len() - e.len()].to_string())
}

/// BIDS entities (`key-value` parts) and the suffix (last part) of a file stem.
pub fn entities(stem: &str) -> (Vec<(String, String)>, String) {
    let mut parts: Vec<&str> = stem.split('_').collect();
    let suffix = parts.pop().unwrap_or_default().to_string();
    let ents = parts.iter().filter_map(|p| p.split_once('-')).map(|(k, v)| (k.to_string(), v.to_string())).collect();
    (ents, suffix)
}

/// Directories to search, from the dataset root (or just the image's directory) down to the image's directory.
fn search_dirs(dir: &Path) -> Vec<PathBuf> {
    let mut up = Vec::new();
    for d in dir.ancestors().take(MAX_UP + 1) {
        up.push(d.to_path_buf());
        if crate::vfs::is_file(&d.join("dataset_description.json")) {
            up.reverse();
            return up;
        }
    }
    vec![dir.to_path_buf()]
}

/// The sidecar files that apply to `image`, most general first (the order they are merged in).
pub fn files(image: &Path) -> Vec<PathBuf> {
    let Some(stem) = stem(image) else { return Vec::new() };
    let dir = image.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
    let dir = if dir.as_os_str().is_empty() { PathBuf::from(".") } else { dir };
    let (ents, suffix) = entities(&stem);
    let mut out = Vec::new();
    for d in search_dirs(&dir) {
        let Ok(rd) = crate::vfs::read_dir(&d) else { continue };
        let mut cands: Vec<(usize, PathBuf)> = rd
            .into_iter()
            .filter(|e| !e.is_dir)
            .map(|e| e.path)
            .filter_map(|p| {
                let name = p.file_name()?.to_string_lossy().to_string();
                let s = name.strip_suffix(".json")?;
                let (je, js) = entities(s);
                (js == suffix && je.iter().all(|e| ents.contains(e)) && crate::vfs::is_file(&p))
                    .then_some((je.len(), p))
            })
            .collect();
        // within a directory, fewer entities = more general = applied first
        cands.sort();
        out.extend(cands.into_iter().map(|(_, p)| p));
    }
    out
}

/// Sidecars that apply to `image`, merged. None if there are none.
pub fn find(image: &Path) -> Option<Sidecar> {
    let mut out = Sidecar::default();
    let mut keys_origin: Vec<(String, usize)> = Vec::new();
    for p in files(image) {
        match crate::vfs::read_to_string(&p)
            .map_err(|e| e.to_string())
            .and_then(|s| serde_json::from_str::<Value>(&s).map_err(|e| e.to_string()))
        {
            Ok(Value::Object(m)) => {
                let src = out.sources.len();
                out.sources.push(p);
                for (k, v) in m {
                    match keys_origin.iter_mut().find(|(kk, _)| *kk == k) {
                        Some(o) => o.1 = src,
                        None => keys_origin.push((k.clone(), src)),
                    }
                    out.fields.insert(k, v);
                }
            }
            Ok(_) => out.errors.push(format!("{}: not a JSON object", p.display())),
            Err(e) => out.errors.push(format!("{}: {e}", p.display())),
        }
    }
    if out.sources.is_empty() && out.errors.is_empty() {
        return None;
    }
    out.origin = out.fields.keys().map(|k| keys_origin.iter().find(|(kk, _)| kk == k).map_or(0, |o| o.1)).collect();
    Some(out)
}

impl Sidecar {
    /// Repetition time in seconds, if the sidecar has one.
    pub fn tr(&self) -> Option<f64> {
        self.fields.get("RepetitionTime").and_then(Value::as_f64)
    }
}
