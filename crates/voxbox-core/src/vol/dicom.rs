//! DICOM: a series of slices (or frames) read into one volume, NIfTI-shaped.
//!
//! Opening any file of a series opens the whole series: the files beside it are scanned (headers only), those with
//! the same Series Instance UID and image orientation kept, and their frames sorted along the slice normal. Frames
//! at the same position (echoes, time points, diffusion directions) become volumes, ordered by echo, temporal
//! position, acquisition and instance number. Three layouts give frames:
//!
//! - classic images: one frame per file;
//! - Siemens mosaics (`MOSAIC` in Image Type): one file holds a volume's slices as tiles; their count is in
//!   (0019,100A) or the CSA header, the slice normal in the CSA header;
//! - enhanced (multi-frame) images: one file holds many frames, each with its position, orientation, spacing,
//!   rescale and diffusion encoding in the per-frame (or shared) functional groups.
//!
//! Pixel data may be stored as is (implicit or explicit VR, deflated datasets) or compressed: JPEG (baseline,
//! extended, lossless), RLE and JPEG 2000 are decoded by dicom-rs's pure-Rust codecs, the files of a series on several
//! threads. JPEG-LS (whose only decoder is a C++ library) and other syntaxes are refused, by name. A lossy syntax, or
//! Lossy Image Compression set, is said in the header (`Lossy`), since its values are not the scanner's.
//! Patient identifiers are never copied into the header fields voxbox shows.
//!
//! Geometry: voxel x runs along a row (Image Orientation's first vector, column spacing), y down the columns (the
//! second vector, row spacing), z between slice positions; DICOM's patient frame is LPS, so x and y of the world are
//! negated for the RAS sform. Diffusion directions (patient frame) are turned into the voxel frame, FSL's convention.

use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use dicom_encoding::adapters::DynPixelDataReader;
use dicom_encoding::transfer_syntax::{Codec, TransferSyntaxIndex};
use dicom_object::mem::InMemElement;
use dicom_object::{InMemDicomObject, OpenFileOptions, Tag};
use dicom_transfer_syntax_registry::TransferSyntaxRegistry;

use super::gradients::{self, Gradients};
use super::nifti::{self, DType, Header, Source};

const SERIES_UID: Tag = Tag(0x0020, 0x000E);
const SERIES_NUMBER: Tag = Tag(0x0020, 0x0011);
const SERIES_DESCRIPTION: Tag = Tag(0x0008, 0x103E);
const IMAGE_TYPE: Tag = Tag(0x0008, 0x0008);
const ROWS: Tag = Tag(0x0028, 0x0010);
const COLUMNS: Tag = Tag(0x0028, 0x0011);
const SAMPLES: Tag = Tag(0x0028, 0x0002);
const PLANAR: Tag = Tag(0x0028, 0x0006);
const BITS_ALLOCATED: Tag = Tag(0x0028, 0x0100);
const BITS_STORED: Tag = Tag(0x0028, 0x0101);
const LOSSY_IMAGE_COMPRESSION: Tag = Tag(0x0028, 0x2110);
const PIXEL_REPRESENTATION: Tag = Tag(0x0028, 0x0103);
const NUMBER_OF_FRAMES: Tag = Tag(0x0028, 0x0008);
const POSITION: Tag = Tag(0x0020, 0x0032);
const ORIENTATION: Tag = Tag(0x0020, 0x0037);
const PIXEL_SPACING: Tag = Tag(0x0028, 0x0030);
const SLICE_THICKNESS: Tag = Tag(0x0018, 0x0050);
const SPACING_BETWEEN_SLICES: Tag = Tag(0x0018, 0x0088);
const RESCALE_INTERCEPT: Tag = Tag(0x0028, 0x1052);
const RESCALE_SLOPE: Tag = Tag(0x0028, 0x1053);
const ECHO_NUMBERS: Tag = Tag(0x0018, 0x0086);
const ECHO_TIME: Tag = Tag(0x0018, 0x0081);
const TEMPORAL_POSITION: Tag = Tag(0x0020, 0x0100);
const ACQUISITION_NUMBER: Tag = Tag(0x0020, 0x0012);
const INSTANCE_NUMBER: Tag = Tag(0x0020, 0x0013);
const REPETITION_TIME: Tag = Tag(0x0018, 0x0080);
const PIXEL_DATA: Tag = Tag(0x7FE0, 0x0010);
const SHARED_GROUPS: Tag = Tag(0x5200, 0x9229);
const PER_FRAME_GROUPS: Tag = Tag(0x5200, 0x9230);
const PLANE_POSITION_SEQ: Tag = Tag(0x0020, 0x9113);
const PLANE_ORIENTATION_SEQ: Tag = Tag(0x0020, 0x9116);
const PIXEL_MEASURES_SEQ: Tag = Tag(0x0028, 0x9110);
const PIXEL_VALUE_TRANSFORMATION_SEQ: Tag = Tag(0x0028, 0x9145);
const FRAME_CONTENT_SEQ: Tag = Tag(0x0020, 0x9111);
const TEMPORAL_POSITION_INDEX: Tag = Tag(0x0020, 0x9128);
const FRAME_ACQUISITION_NUMBER: Tag = Tag(0x0020, 0x9156);
const MR_ECHO_SEQ: Tag = Tag(0x0018, 0x9114);
const EFFECTIVE_ECHO_TIME: Tag = Tag(0x0018, 0x9082);
const MR_DIFFUSION_SEQ: Tag = Tag(0x0018, 0x9117);
const DIFFUSION_B_VALUE: Tag = Tag(0x0018, 0x9087);
const DIFFUSION_DIRECTION_SEQ: Tag = Tag(0x0018, 0x9076);
const DIFFUSION_ORIENTATION: Tag = Tag(0x0018, 0x9089);
const SIEMENS_MOSAIC_COUNT: Tag = Tag(0x0019, 0x100A);
const SIEMENS_B_VALUE: Tag = Tag(0x0019, 0x100C);
const SIEMENS_GRADIENT: Tag = Tag(0x0019, 0x100E);
const SIEMENS_CSA_IMAGE: Tag = Tag(0x0029, 0x1010);

/// Attributes shown in the header pane (never patient identifiers), with their names.
const SHOWN: &[(Tag, &str)] = &[
    (Tag(0x0008, 0x0060), "Modality"),
    (Tag(0x0008, 0x0070), "Manufacturer"),
    (Tag(0x0008, 0x1090), "ManufacturerModelName"),
    (Tag(0x0018, 0x0087), "MagneticFieldStrength"),
    (SERIES_NUMBER, "SeriesNumber"),
    (SERIES_DESCRIPTION, "SeriesDescription"),
    (Tag(0x0018, 0x1030), "ProtocolName"),
    (IMAGE_TYPE, "ImageType"),
    (Tag(0x0018, 0x0020), "ScanningSequence"),
    (Tag(0x0018, 0x0023), "MRAcquisitionType"),
    (REPETITION_TIME, "RepetitionTime"),
    (ECHO_TIME, "EchoTime"),
    (Tag(0x0018, 0x0082), "InversionTime"),
    (Tag(0x0018, 0x1314), "FlipAngle"),
    (SLICE_THICKNESS, "SliceThickness"),
    (SPACING_BETWEEN_SLICES, "SpacingBetweenSlices"),
    (Tag(0x0018, 0x0095), "PixelBandwidth"),
    (Tag(0x0028, 0x2112), "LossyImageCompressionRatio"),
    (Tag(0x0028, 0x2114), "LossyImageCompressionMethod"),
    (Tag(0x0008, 0x0016), "SOPClassUID"),
];

/// The SOP class of a DICOMDIR (a CD's index of its files, not an image).
const DIRECTORY_SOP_CLASS: &str = "1.2.840.10008.1.3.10";

/// Transfer syntaxes that may lose information (JPEG baseline and extended, JPEG-LS near-lossless, JPEG 2000 lossy,
/// HTJ2K lossy, JPEG XL lossy).
const LOSSY: &[&str] = &[
    "1.2.840.10008.1.2.4.50",
    "1.2.840.10008.1.2.4.51",
    "1.2.840.10008.1.2.4.81",
    "1.2.840.10008.1.2.4.91",
    "1.2.840.10008.1.2.4.93",
    "1.2.840.10008.1.2.4.203",
    "1.2.840.10008.1.2.4.111",
    "1.2.840.10008.1.2.4.112",
];

/// How the pixel data of a transfer syntax is read: as stored (`None`), or through a decoder. An error says why a
/// syntax can't be read.
fn pixel_decoder(ts: &str) -> Result<Option<&'static DynPixelDataReader>, String> {
    static REGISTRY: TransferSyntaxRegistry = TransferSyntaxRegistry;
    match REGISTRY.get(ts).map(|t| t.codec()) {
        // stored as is, or the whole dataset deflated (the pixel data inside then is as is)
        Some(Codec::None | Codec::Dataset(Some(_))) => Ok(None),
        Some(Codec::EncapsulatedPixelData(Some(reader), _)) => Ok(Some(reader)),
        _ => {
            let name = transfer_syntax_name(ts);
            let why = match name {
                "JPEG-LS" => ": its only decoder is a C++ library, which voxbox's static build leaves out",
                "JPEG 2000" | "High-Throughput JPEG 2000" if cfg!(target_arch = "wasm32") => {
                    " in the browser (the terminal app reads it)"
                }
                _ => "",
            };
            Err(format!(
                "compressed DICOM ({name}) is not supported{why}; convert it with `gdcmconv --raw` or dcm2niix"
            ))
        }
    }
}

fn transfer_syntax_name(uid: &str) -> &'static str {
    match uid {
        "1.2.840.10008.1.2" => "Implicit VR Little Endian",
        "1.2.840.10008.1.2.1" => "Explicit VR Little Endian",
        "1.2.840.10008.1.2.2" => "Explicit VR Big Endian",
        "1.2.840.10008.1.2.1.99" => "Deflated Explicit VR Little Endian",
        "1.2.840.10008.1.2.4.50" => "JPEG Baseline",
        "1.2.840.10008.1.2.4.51" => "JPEG Extended",
        "1.2.840.10008.1.2.4.57" | "1.2.840.10008.1.2.4.70" => "JPEG Lossless",
        "1.2.840.10008.1.2.4.80" | "1.2.840.10008.1.2.4.81" => "JPEG-LS",
        "1.2.840.10008.1.2.4.90" | "1.2.840.10008.1.2.4.91" => "JPEG 2000",
        "1.2.840.10008.1.2.4.92" | "1.2.840.10008.1.2.4.93" => "JPEG 2000 Part 2",
        "1.2.840.10008.1.2.4.201" | "1.2.840.10008.1.2.4.202" | "1.2.840.10008.1.2.4.203" => {
            "High-Throughput JPEG 2000"
        }
        "1.2.840.10008.1.2.4.110" | "1.2.840.10008.1.2.4.111" | "1.2.840.10008.1.2.4.112" => "JPEG XL",
        "1.2.840.10008.1.2.4.100"
        | "1.2.840.10008.1.2.4.101"
        | "1.2.840.10008.1.2.4.102"
        | "1.2.840.10008.1.2.4.103"
        | "1.2.840.10008.1.2.4.104"
        | "1.2.840.10008.1.2.4.105"
        | "1.2.840.10008.1.2.4.106" => "MPEG video",
        "1.2.840.10008.1.2.5" => "RLE Lossless",
        _ => "an unknown transfer syntax",
    }
}

// ---- reading attributes ----

fn el(o: &InMemDicomObject, t: Tag) -> Option<&InMemElement> {
    o.element_opt(t).ok().flatten()
}

fn text(o: &InMemDicomObject, t: Tag) -> Option<String> {
    let s = el(o, t)?.to_str().ok()?.trim_matches(|c: char| c == '\0' || c.is_whitespace()).to_string();
    (!s.is_empty()).then_some(s)
}

fn floats(o: &InMemDicomObject, t: Tag) -> Option<Vec<f64>> {
    let e = el(o, t)?;
    if let Ok(v) = e.to_multi_float64()
        && !v.is_empty()
    {
        return Some(v);
    }
    // a private FD read without its VR (implicit VR): raw little-endian doubles
    let b = e.to_bytes().ok()?;
    (b.len() >= 8 && b.len() % 8 == 0).then(|| b.as_chunks::<8>().0.iter().map(|c| f64::from_le_bytes(*c)).collect())
}

fn float(o: &InMemDicomObject, t: Tag) -> Option<f64> {
    floats(o, t)?.first().copied().filter(|v| v.is_finite())
}

fn int(o: &InMemDicomObject, t: Tag) -> Option<i64> {
    let e = el(o, t)?;
    e.to_int::<i64>().ok().or_else(|| e.to_float64().ok().map(|v| v as i64))
}

/// The first item of sequence `t`.
fn item(o: &InMemDicomObject, t: Tag) -> Option<&InMemDicomObject> {
    el(o, t)?.items()?.first()
}

/// Functional group `seq` of a frame: its per-frame item, else the shared one.
fn group<'a>(
    frame: Option<&'a InMemDicomObject>,
    shared: Option<&'a InMemDicomObject>,
    seq: Tag,
) -> Option<&'a InMemDicomObject> {
    frame.and_then(|f| item(f, seq)).or_else(|| shared.and_then(|s| item(s, seq)))
}

/// `t` at the top level, else in any functional group of the shared item (enhanced images keep TR, flip angle, …
/// there).
fn deep(o: &InMemDicomObject, shared: Option<&InMemDicomObject>, t: Tag) -> Option<String> {
    text(o, t).or_else(|| {
        let s = shared?;
        s.iter().filter_map(|e| e.items()?.first()).find_map(|i| text(i, t))
    })
}

// ---- Siemens CSA header ----

/// The values of `name` in a Siemens CSA header (`SV10` or the older layout), as text.
pub fn csa_values(b: &[u8], name: &str) -> Option<Vec<String>> {
    let u32_at = |o: usize| b.get(o..o + 4).map(|s| u32::from_le_bytes(s.try_into().unwrap()));
    let mut o = if b.starts_with(b"SV10") { 8 } else { 0 };
    let n = u32_at(o)? as usize;
    o += 8;
    for _ in 0..n.min(512) {
        let tag_name = b.get(o..o + 64)?;
        let end = tag_name.iter().position(|&c| c == 0).unwrap_or(64);
        let tag_name = std::str::from_utf8(&tag_name[..end]).unwrap_or("");
        let items = u32_at(o + 76)? as usize;
        o += 84;
        let mut values = Vec::new();
        for _ in 0..items.min(1024) {
            let len = u32_at(o + 4)? as usize;
            o += 16;
            let v = b.get(o..o + len)?;
            let s = String::from_utf8_lossy(v).trim_matches(|c: char| c == '\0' || c.is_whitespace()).to_string();
            if !s.is_empty() {
                values.push(s);
            }
            o += len.div_ceil(4) * 4;
        }
        if tag_name == name {
            return Some(values);
        }
    }
    None
}

fn csa_floats(b: &[u8], name: &str) -> Option<Vec<f64>> {
    let v: Vec<f64> = csa_values(b, name)?.iter().filter_map(|s| s.parse().ok()).collect();
    (!v.is_empty()).then_some(v)
}

// ---- recognising files ----

/// Whether a file name could be a DICOM file: `.dcm`, `.ima`, no extension, or a numeric one (`IM.0001`, uids).
pub fn maybe_dicom_name(p: &Path) -> bool {
    let name = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    if name.starts_with('.') || name == "dicomdir" {
        return false;
    }
    match name.rsplit_once('.') {
        None => true,
        Some((_, ext)) => ext == "dcm" || ext == "ima" || ext.chars().all(|c| c.is_ascii_digit()),
    }
}

/// Named like a DICOM file (`.dcm`, `.ima`): listed and opened as DICOM without looking inside.
pub fn has_dicom_extension(p: &Path) -> bool {
    let name = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    name.ends_with(".dcm") || name.ends_with(".ima")
}

/// Whether the file has the DICOM magic (`DICM` after the 128-byte preamble). False if it can't be read (yet).
pub fn has_magic(p: &Path) -> bool {
    let Ok(mut r) = crate::vfs::open(p) else { return false };
    let mut b = [0u8; 132];
    r.read_exact(&mut b).is_ok() && &b[128..] == b"DICM"
}

/// Is `p` a DICOM file? By extension, or (for names without one) by its magic.
pub fn is_dicom(p: &Path) -> bool {
    has_dicom_extension(p) || (maybe_dicom_name(p) && !nifti_like(p) && has_magic(p))
}

fn nifti_like(p: &Path) -> bool {
    crate::files::is_image(p) && !has_dicom_extension(p)
}

/// Series members told by someone who could read the folder's headers (the server, for the browser, which can't
/// without fetching every file): each member → the series' files.
static KNOWN: std::sync::Mutex<std::collections::BTreeMap<PathBuf, Arc<Vec<PathBuf>>>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

/// Record that `image`'s series is `files` (empty: asked, but nobody could tell; the folder is read then).
pub fn set_series(image: &Path, files: Vec<PathBuf>) {
    let files = Arc::new(files);
    let mut k = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    for f in files.iter().chain(std::iter::once(&image.to_path_buf())) {
        k.insert(f.clone(), files.clone());
    }
}

/// What `set_series` recorded for `image`, if anything.
pub fn known_series(image: &Path) -> Option<Vec<PathBuf>> {
    KNOWN.lock().unwrap_or_else(|e| e.into_inner()).get(image).map(|v| v.to_vec())
}

/// A DICOM image's Series Instance UID, from the start of its header; None if it isn't a DICOM image (or a
/// DICOMDIR, or can't be read).
pub fn series_uid(p: &Path) -> Option<String> {
    series_head(p, &Arc::new(AtomicU64::new(0))).map(|h| h.uid)
}

/// What the start of an image's header says about its series.
struct Head {
    uid: String,
    number: i64,
    description: String,
}

/// Series Instance UID, Number and Description: they come early, so reading stops before the image's private
/// groups (and its pixels).
fn series_head(p: &Path, counter: &Arc<AtomicU64>) -> Option<Head> {
    if !has_dicom_extension(p) && !(maybe_dicom_name(p) && has_magic(p)) {
        return None;
    }
    let r = nifti::open_buffered(p, counter, HEADER_BUFFER).ok()?;
    let obj = OpenFileOptions::new().read_until(Tag(0x0020, 0x0012)).from_reader(r).ok()?;
    if obj.meta().media_storage_sop_class_uid().trim_end_matches('\0') == DIRECTORY_SOP_CLASS {
        return None;
    }
    Some(Head {
        uid: text(&obj, SERIES_UID).unwrap_or_default(),
        number: int(&obj, SERIES_NUMBER).unwrap_or(i64::MAX),
        description: text(&obj, SERIES_DESCRIPTION).unwrap_or_default(),
    })
}

/// One DICOM series among a folder's files.
#[derive(Debug, Clone, PartialEq)]
pub struct SeriesGroup {
    /// Series Number (`i64::MAX` without one).
    pub number: i64,
    pub description: String,
    /// Its files, by name: the first is the one the browser opens it by.
    pub files: Vec<PathBuf>,
}

impl SeriesGroup {
    /// `#2 AAHScout · 1 file`.
    pub fn label(&self) -> String {
        let n = self.files.len();
        let number = if self.number == i64::MAX { "#?".to_string() } else { format!("#{}", self.number) };
        let desc = if self.description.is_empty() { "(no description)" } else { &self.description };
        format!("{number} {desc} · {n} file{}", if n == 1 { "" } else { "s" })
    }
}

/// Folders scanned lately: (folder, its modification time, how many files were given) → its series. A folder
/// whose files change gets a new modification time, so it is scanned again.
type ScanKey = (PathBuf, Option<std::time::SystemTime>, usize);
static SCANNED: std::sync::Mutex<Vec<(ScanKey, Arc<Vec<SeriesGroup>>)>> = std::sync::Mutex::new(Vec::new());
const SCANNED_MAX: usize = 256;

/// Reading headers on this many threads: on a network mount each one waits on a round trip, not on the disk
/// (measured on an NFS mount: one thread reads about 50 headers a second, 32 about 900).
#[cfg(not(target_arch = "wasm32"))]
const SCAN_THREADS: usize = 32;

/// Headers are read this much at a time (not the 1 MiB images are): a network mount fetches what is asked for.
const HEADER_BUFFER: usize = 64 << 10;

/// The DICOM series among `files` (those in folder `dir`; files that aren't DICOM images are left out), in
/// series-number order. Only the start of each header is read, on several threads; the result is remembered
/// for the folder as long as it doesn't change.
pub fn series_in(dir: &Path, files: &[PathBuf]) -> Vec<SeriesGroup> {
    let candidates: Vec<&PathBuf> = files.iter().filter(|p| has_dicom_extension(p) || maybe_dicom_name(p)).collect();
    if candidates.is_empty() {
        return Vec::new();
    }
    #[cfg(not(target_arch = "wasm32"))]
    let mtime = std::fs::metadata(dir).and_then(|m| m.modified()).ok();
    #[cfg(target_arch = "wasm32")]
    let mtime: Option<std::time::SystemTime> = None;
    let key: ScanKey = (dir.to_path_buf(), mtime, candidates.len());
    if mtime.is_some()
        && let Some((_, g)) = SCANNED.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(k, _)| *k == key)
    {
        return g.to_vec();
    }
    let heads = read_heads(&candidates);
    let mut groups: Vec<(String, SeriesGroup)> = Vec::new();
    for (p, h) in candidates.iter().zip(heads) {
        let Some(h) = h else { continue };
        match groups.iter_mut().find(|(u, _)| *u == h.uid) {
            Some((_, g)) => {
                g.number = g.number.min(h.number);
                if g.description.is_empty() {
                    g.description = h.description;
                }
                g.files.push((*p).clone());
            }
            None => groups
                .push((h.uid, SeriesGroup { number: h.number, description: h.description, files: vec![(*p).clone()] })),
        }
    }
    let mut groups: Vec<SeriesGroup> = groups.into_iter().map(|(_, g)| g).collect();
    for g in &mut groups {
        g.files.sort();
    }
    groups.sort_by(|a, b| a.number.cmp(&b.number).then(a.files[0].cmp(&b.files[0])));
    if mtime.is_some() {
        let mut s = SCANNED.lock().unwrap_or_else(|e| e.into_inner());
        s.retain(|(k, _)| k.0 != key.0);
        if s.len() >= SCANNED_MAX {
            s.remove(0);
        }
        s.push((key, Arc::new(groups.clone())));
    }
    groups
}

/// `series_head` of each file, in order: on several threads, natively.
fn read_heads(files: &[&PathBuf]) -> Vec<Option<Head>> {
    let counter = Arc::new(AtomicU64::new(0));
    #[cfg(not(target_arch = "wasm32"))]
    if files.len() > 1 {
        let chunk = files.len().div_ceil(SCAN_THREADS);
        return std::thread::scope(|s| {
            let handles: Vec<_> = files
                .chunks(chunk)
                .map(|part| {
                    let counter = counter.clone();
                    s.spawn(move || part.iter().map(|p| series_head(p, &counter)).collect::<Vec<_>>())
                })
                .collect();
            handles.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
        });
    }
    files.iter().map(|p| series_head(p, &counter)).collect()
}

/// The series of folders listed so far (`set_dir_series`): the browser shows a row per series.
static DIRS: std::sync::Mutex<std::collections::BTreeMap<PathBuf, Arc<Vec<SeriesGroup>>>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

/// Record folder `dir`'s series (and so each series' members, for opening them: `set_series`).
pub fn set_dir_series(dir: &Path, groups: Vec<SeriesGroup>) {
    for g in &groups {
        if let Some(first) = g.files.first() {
            set_series(first, g.files.clone());
        }
    }
    DIRS.lock().unwrap_or_else(|e| e.into_inner()).insert(dir.to_path_buf(), Arc::new(groups));
}

/// `set_dir_series` from a server listing's `series`: `[{number, description, files: [names in dir]}]`. Anything
/// malformed is left out.
pub fn set_dir_series_json(dir: &Path, json: &str) {
    let Ok(serde_json::Value::Array(groups)) = serde_json::from_str::<serde_json::Value>(json) else { return };
    let groups = groups
        .iter()
        .map(|g| SeriesGroup {
            number: g["number"].as_i64().unwrap_or(i64::MAX),
            description: g["description"].as_str().unwrap_or_default().to_string(),
            files: g["files"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|f| f.as_str())
                .map(|f| dir.join(f))
                .collect(),
        })
        .filter(|g| !g.files.is_empty())
        .collect();
    set_dir_series(dir, groups);
}

/// What `set_dir_series` recorded for folder `dir`, if anything.
pub fn dir_series(dir: &Path) -> Option<Arc<Vec<SeriesGroup>>> {
    DIRS.lock().unwrap_or_else(|e| e.into_inner()).get(dir).cloned()
}

/// The files opening `image` reads: its series' files when known (`set_series`), else those beside it that could
/// belong to it (by name; not read).
pub fn folder_files(image: &Path) -> Vec<PathBuf> {
    if let Some(files) = known_series(image).filter(|f| !f.is_empty()) {
        return files;
    }
    let dir = image.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let mut out: Vec<PathBuf> = crate::vfs::read_dir(dir)
        .map(|es| es.into_iter().filter(|e| !e.is_dir && maybe_dicom_name(&e.path)).map(|e| e.path).collect())
        .unwrap_or_default();
    if !out.iter().any(|p| p == image) {
        out.push(image.to_path_buf());
    }
    out.sort();
    out
}

use std::io::Read;

// ---- scanning ----

/// One 2D image: a classic file, a mosaic tile, or a frame of an enhanced file.
#[derive(Debug, Clone)]
struct Frame {
    file: usize,
    /// Frame in the file (enhanced) or tile (mosaic); 0 for a classic image.
    index: usize,
    position: [f64; 3],
    orientation: [f64; 6],
    /// Row spacing (between rows), column spacing (between columns).
    spacing: [f64; 2],
    slope: f64,
    inter: f64,
    /// Volume order: echo, temporal position, acquisition, instance, then file and frame.
    echo: f64,
    temporal: i64,
    acquisition: i64,
    instance: i64,
    bvalue: Option<f64>,
    gradient: Option<[f64; 3]>,
}

/// What a header scan learns about a file.
#[derive(Debug, Clone)]
struct Scanned {
    path: PathBuf,
    series: String,
    transfer_syntax: String,
    /// Stored image width (a whole mosaic's).
    cols: usize,
    /// Frame (or tile) size.
    frame_rows: usize,
    frame_cols: usize,
    bits: u16,
    /// Bits Stored: a decoder gives signed values unextended from here.
    bits_stored: u16,
    signed: bool,
    samples: u16,
    /// Compressed with a loss (by its transfer syntax, or Lossy Image Compression 01).
    lossy: bool,
    mosaic: Option<(usize, usize)>, // (tiles, tiles per side)
    frames: Vec<Frame>,
    attrs: Vec<(String, String)>,
    tr: Option<f64>,
    /// Spacing between slices (or their thickness): a single slice's depth.
    slice_gap: Option<f64>,
}

fn arr3(v: &[f64]) -> Option<[f64; 3]> {
    (v.len() >= 3).then(|| [v[0], v[1], v[2]])
}

fn arr6(v: &[f64]) -> Option<[f64; 6]> {
    (v.len() >= 6).then(|| [v[0], v[1], v[2], v[3], v[4], v[5]])
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn norm(a: [f64; 3]) -> f64 {
    dot(a, a).sqrt()
}

fn unit(a: [f64; 3]) -> [f64; 3] {
    let n = norm(a);
    if n > 0.0 { a.map(|x| x / n) } else { a }
}

fn open_dicom(
    path: &Path,
    counter: &Arc<AtomicU64>,
    header_only: bool,
) -> Result<dicom_object::DefaultDicomObject, String> {
    let r = if header_only {
        nifti::open_buffered(path, counter, HEADER_BUFFER)?
    } else {
        nifti::open_plain(path, counter)?
    };
    let mut opts = OpenFileOptions::new();
    if header_only {
        opts = opts.read_until(PIXEL_DATA);
    }
    opts.from_reader(r).map_err(|e| e.to_string())
}

/// Read a file's header (not its pixel data) into a `Scanned`, `file` being its index in the folder.
fn scan(path: &Path, file: usize, counter: &Arc<AtomicU64>) -> Result<Scanned, String> {
    scan_header(path, file, counter).map_err(|e| format!("{}: {e}", path.display()))
}

fn scan_header(path: &Path, file: usize, counter: &Arc<AtomicU64>) -> Result<Scanned, String> {
    let obj = open_dicom(path, counter, true)?;
    if obj.meta().media_storage_sop_class_uid().trim_end_matches('\0') == DIRECTORY_SOP_CLASS {
        return Err("a DICOMDIR (the index of a DICOM disc): open one of the images it lists".into());
    }
    let ts = obj.meta().transfer_syntax().trim_end_matches('\0').to_string();
    let o: &InMemDicomObject = &obj;
    let series = text(o, SERIES_UID).unwrap_or_default();
    let rows = int(o, ROWS).ok_or("no Rows")? as usize;
    let cols = int(o, COLUMNS).ok_or("no Columns")? as usize;
    let bits = int(o, BITS_ALLOCATED).unwrap_or(16) as u16;
    let bits_stored = int(o, BITS_STORED).map(|b| b as u16).filter(|&b| b > 0 && b <= bits).unwrap_or(bits);
    let signed = int(o, PIXEL_REPRESENTATION).unwrap_or(0) == 1;
    let samples = int(o, SAMPLES).unwrap_or(1) as u16;
    // (decoders give colour interleaved, whatever the planar configuration)
    if samples == 3 && int(o, PLANAR).unwrap_or(0) != 0 && matches!(pixel_decoder(&ts), Ok(None)) {
        return Err("colour planes stored separately (planar configuration 1) are not supported".into());
    }
    let lossy = LOSSY.contains(&ts.as_str()) || text(o, LOSSY_IMAGE_COMPRESSION).is_some_and(|v| v.trim() == "01");
    let shared = item(o, SHARED_GROUPS);
    let image_type = text(o, IMAGE_TYPE).unwrap_or_default().to_uppercase();
    let csa = el(o, SIEMENS_CSA_IMAGE).and_then(|e| e.to_bytes().ok()).map(|b| b.into_owned());

    let base = Frame {
        file,
        index: 0,
        position: floats(o, POSITION).as_deref().and_then(arr3).unwrap_or([0.0; 3]),
        orientation: floats(o, ORIENTATION).as_deref().and_then(arr6).unwrap_or([1.0, 0.0, 0.0, 0.0, 1.0, 0.0]),
        spacing: floats(o, PIXEL_SPACING).filter(|v| v.len() >= 2).map(|v| [v[0], v[1]]).unwrap_or([1.0, 1.0]),
        slope: float(o, RESCALE_SLOPE).filter(|s| *s != 0.0).unwrap_or(1.0),
        inter: float(o, RESCALE_INTERCEPT).unwrap_or(0.0),
        echo: float(o, ECHO_NUMBERS).unwrap_or(0.0),
        temporal: int(o, TEMPORAL_POSITION).unwrap_or(0),
        acquisition: int(o, ACQUISITION_NUMBER).unwrap_or(0),
        instance: int(o, INSTANCE_NUMBER).unwrap_or(0),
        bvalue: float(o, DIFFUSION_B_VALUE).or_else(|| float(o, SIEMENS_B_VALUE)),
        gradient: floats(o, DIFFUSION_ORIENTATION).or_else(|| floats(o, SIEMENS_GRADIENT)).as_deref().and_then(arr3),
    };
    let slice_gap = float(o, SPACING_BETWEEN_SLICES).or_else(|| float(o, SLICE_THICKNESS)).filter(|s| *s > 0.0);

    let mut frames = Vec::new();
    let (mut frame_rows, mut frame_cols, mut mosaic) = (rows, cols, None);
    if let Some(pf) = el(o, PER_FRAME_GROUPS).and_then(|e| e.items()) {
        // enhanced: one frame per per-frame item
        let n = int(o, NUMBER_OF_FRAMES).unwrap_or(pf.len() as i64).max(0) as usize;
        for (k, f) in pf.iter().take(n).enumerate() {
            let fr = Some(f);
            let mut x = base.clone();
            x.index = k;
            if let Some(p) = group(fr, shared, PLANE_POSITION_SEQ).and_then(|g| floats(g, POSITION)) {
                x.position = arr3(&p).unwrap_or(x.position);
            }
            if let Some(v) = group(fr, shared, PLANE_ORIENTATION_SEQ).and_then(|g| floats(g, ORIENTATION)) {
                x.orientation = arr6(&v).unwrap_or(x.orientation);
            }
            if let Some(v) = group(fr, shared, PIXEL_MEASURES_SEQ).and_then(|g| floats(g, PIXEL_SPACING))
                && v.len() >= 2
            {
                x.spacing = [v[0], v[1]];
            }
            if let Some(g) = group(fr, shared, PIXEL_VALUE_TRANSFORMATION_SEQ) {
                x.slope = float(g, RESCALE_SLOPE).filter(|s| *s != 0.0).unwrap_or(x.slope);
                x.inter = float(g, RESCALE_INTERCEPT).unwrap_or(x.inter);
            }
            if let Some(g) = group(fr, shared, FRAME_CONTENT_SEQ) {
                x.temporal = int(g, TEMPORAL_POSITION_INDEX).unwrap_or(x.temporal);
                x.acquisition = int(g, FRAME_ACQUISITION_NUMBER).unwrap_or(x.acquisition);
            }
            if let Some(te) = group(fr, shared, MR_ECHO_SEQ).and_then(|g| float(g, EFFECTIVE_ECHO_TIME)) {
                x.echo = te;
            }
            if let Some(g) = group(fr, shared, MR_DIFFUSION_SEQ) {
                x.bvalue = float(g, DIFFUSION_B_VALUE).or(x.bvalue);
                x.gradient = item(g, DIFFUSION_DIRECTION_SEQ)
                    .and_then(|d| floats(d, DIFFUSION_ORIENTATION))
                    .as_deref()
                    .and_then(arr3)
                    .or(x.gradient);
            }
            frames.push(x);
        }
    } else if image_type.contains("MOSAIC") {
        let n = int(o, SIEMENS_MOSAIC_COUNT)
            .map(|n| n as usize)
            .or_else(|| csa.as_deref().and_then(|c| csa_values(c, "NumberOfImagesInMosaic")?.first()?.parse().ok()))
            .filter(|&n| n > 0)
            .ok_or("a mosaic without its number of images")?;
        let side = (n as f64).sqrt().ceil() as usize;
        frame_rows = rows / side;
        frame_cols = cols / side;
        mosaic = Some((n, side));
        let row_dir = arr3(&base.orientation[..3]).unwrap();
        let col_dir = arr3(&base.orientation[3..]).unwrap();
        let normal = csa
            .as_deref()
            .and_then(|c| csa_floats(c, "SliceNormalVector"))
            .as_deref()
            .and_then(arr3)
            .map(unit)
            .unwrap_or_else(|| unit(cross(row_dir, col_dir)));
        // the stored position is the mosaic's corner: move it to the first tile's
        let [sr, sc] = base.spacing;
        let shift_c = sc * (cols - frame_cols) as f64 / 2.0;
        let shift_r = sr * (rows - frame_rows) as f64 / 2.0;
        let p0: [f64; 3] = std::array::from_fn(|i| base.position[i] + row_dir[i] * shift_c + col_dir[i] * shift_r);
        let gap = slice_gap.unwrap_or(1.0);
        for k in 0..n {
            let mut x = base.clone();
            x.index = k;
            x.position = std::array::from_fn(|i| p0[i] + normal[i] * gap * k as f64);
            frames.push(x);
        }
    } else {
        // frames without per-frame geometry (a multi-frame image without functional groups, a cine): volumes at one
        // position
        let n = int(o, NUMBER_OF_FRAMES).unwrap_or(1).max(1) as usize;
        for k in 0..n {
            let mut x = base.clone();
            x.index = k;
            x.temporal += k as i64;
            frames.push(x);
        }
    }

    let mut attrs: Vec<(String, String)> = SHOWN
        .iter()
        .filter_map(|(t, name)| deep(o, shared, *t).map(|v| (name.to_string(), v.replace('\\', " \\ "))))
        .collect();
    attrs.push(("TransferSyntax".into(), format!("{} ({ts})", transfer_syntax_name(&ts))));
    let tr = deep(o, shared, REPETITION_TIME).and_then(|s| s.parse::<f64>().ok());
    Ok(Scanned {
        path: path.to_path_buf(),
        series,
        transfer_syntax: ts,
        cols,
        frame_rows,
        frame_cols,
        bits,
        bits_stored,
        signed,
        samples,
        lossy,
        mosaic,
        frames,
        attrs,
        tr,
        slice_gap,
    })
}

// ---- assembling ----

/// Orientation and frame size, rounded: frames that can share a volume.
fn stack_key(s: &Scanned, f: &Frame) -> (Vec<i64>, usize, usize) {
    (f.orientation.iter().map(|v| (v * 1e4).round() as i64).collect(), s.frame_rows, s.frame_cols)
}

fn volume_order(a: &Frame, b: &Frame) -> Ordering {
    a.echo
        .total_cmp(&b.echo)
        .then(a.temporal.cmp(&b.temporal))
        .then(a.acquisition.cmp(&b.acquisition))
        .then(a.instance.cmp(&b.instance))
        .then(a.file.cmp(&b.file))
        .then(a.index.cmp(&b.index))
}

/// A DICOM series read into a volume: header, voxel bytes (native endian) and gradient table.
pub struct Series {
    pub header: Header,
    pub data: Vec<u8>,
    pub gradients: Option<Gradients>,
}

/// Read the series `image` belongs to (with the files beside it).
pub fn read(image: &Path, counter: &Arc<AtomicU64>) -> Result<Series, String> {
    // the series' files: known (from a listing), else found by a quick look at the start of each header in the
    // folder, so a flat folder of many series isn't scanned in full
    let files = match known_series(image).filter(|f| !f.is_empty()) {
        Some(f) => f,
        None => {
            let dir = image.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
            let group = series_in(dir, &folder_files(image)).into_iter().find(|g| g.files.iter().any(|f| f == image));
            group.map(|g| g.files).unwrap_or_else(|| vec![image.to_path_buf()])
        }
    };
    let mut scans: Vec<Scanned> = Vec::new();
    let mut own = None;
    for p in files.iter().chain((!files.iter().any(|f| f == image)).then_some(&image.to_path_buf())) {
        match scan(p, scans.len(), counter) {
            Ok(s) => {
                if p == image {
                    own = Some(scans.len());
                }
                scans.push(s);
            }
            Err(e) if p == image => return Err(e),
            Err(_) => {}
        }
    }
    let own = own.ok_or_else(|| format!("{}: not a DICOM file", image.display()))?;
    let series = scans[own].series.clone();
    let key = stack_key(&scans[own], &scans[own].frames[0]);
    // every file must be readable before anything is allocated (a series may mix transfer syntaxes)
    for s in scans.iter().filter(|s| s.series == series) {
        pixel_decoder(&s.transfer_syntax).map_err(|e| format!("{}: {e}", s.path.display()))?;
        if s.transfer_syntax == "1.2.840.10008.1.2.4.51" && s.bits_stored > 8 {
            return Err(format!(
                "{}: 12-bit JPEG Extended is not supported (its pure-Rust decoder reads 8-bit only); convert it with \
                 `gdcmconv --raw` or dcm2niix",
                s.path.display()
            ));
        }
    }

    // the frames of this series and orientation
    let mut frames: Vec<Frame> = scans
        .iter()
        .filter(|s| s.series == series)
        .flat_map(|s| s.frames.iter().filter(|f| stack_key(s, f) == key).cloned())
        .collect();
    let other_stacks =
        scans.iter().filter(|s| s.series == series).any(|s| s.frames.iter().any(|f| stack_key(s, f) != key));
    let first = &scans[own];
    let (rows, cols) = (first.frame_rows, first.frame_cols);
    let o = first.frames[0].orientation;
    let (row_dir, col_dir) = (unit([o[0], o[1], o[2]]), unit([o[3], o[4], o[5]]));
    let normal = unit(cross(row_dir, col_dir));

    // positions along the normal; frames within 1/100 of a slice gap share one
    frames.sort_by(|a, b| dot(a.position, normal).total_cmp(&dot(b.position, normal)).then(volume_order(a, b)));
    let d: Vec<f64> = frames.iter().map(|f| dot(f.position, normal)).collect();
    let span = d.last().unwrap() - d[0];
    let tol = (span / frames.len().max(1) as f64 / 100.0).max(1e-3);
    let mut starts = vec![0];
    for i in 1..d.len() {
        if d[i] - d[starts[starts.len() - 1]] > tol {
            starts.push(i);
        }
    }
    let npos = starts.len();
    let nt = frames.len() / npos;
    if nt * npos != frames.len() || starts.windows(2).any(|w| w[1] - w[0] != nt) {
        return Err(format!(
            "{}: {} images at {npos} slice positions: the series is incomplete or mixes images that don't stack",
            image.display(),
            frames.len()
        ));
    }
    // each position's frames in volume order (the sort did that)
    let at = |s: usize, t: usize| &frames[starts[s] + t];

    // geometry (LPS): x along a row, y down a column, z from the first slice to the last
    let [sr, sc] = at(0, 0).spacing;
    let p0 = at(0, 0).position;
    let z = if npos > 1 {
        let pl = at(npos - 1, 0).position;
        std::array::from_fn(|i| (pl[i] - p0[i]) / (npos - 1) as f64)
    } else {
        normal.map(|v| v * first.slice_gap.unwrap_or(1.0))
    };
    let mut uneven = false;
    for s in 1..npos {
        let g = dot(at(s, 0).position, normal) - dot(at(s - 1, 0).position, normal);
        if (g - norm(z)).abs() > 0.01 * norm(z).max(1e-6) {
            uneven = true;
        }
    }
    let cols_lps = [row_dir.map(|v| v * sc), col_dir.map(|v| v * sr), z];
    let mut srow = [[0.0; 4]; 3];
    for r in 0..3 {
        let flip = if r < 2 { -1.0 } else { 1.0 };
        for (c, col) in cols_lps.iter().enumerate() {
            srow[r][c] = flip * col[r];
        }
        srow[r][3] = flip * p0[r];
    }

    // voxel type, and whether the rescale differs between frames (then values become float32)
    let dtype = match (first.samples, first.bits, first.signed) {
        (1, 8, false) => DType::U8,
        (1, 8, true) => DType::I8,
        (1, 16, false) => DType::U16,
        (1, 16, true) => DType::I16,
        (1, 32, false) => DType::U32,
        (1, 32, true) => DType::I32,
        (3, 8, _) => DType::Rgb24,
        (s, b, _) => return Err(format!("{}: {s} sample(s) of {b} bits are not supported", image.display())),
    };
    let (slope, inter) = (at(0, 0).slope, at(0, 0).inter);
    let varying = frames.iter().any(|f| f.slope != slope || f.inter != inter);
    let out_type = if varying && !dtype.is_color() { DType::F32 } else { dtype };
    let in_size = dtype.size();
    let plane = rows * cols;
    let nbytes =
        plane.checked_mul(npos * nt).and_then(|n| n.checked_mul(out_type.size())).ok_or("dimensions overflow")?;
    let mut data = Vec::new();
    data.try_reserve_exact(nbytes).map_err(|_| format!("cannot allocate {nbytes} bytes for the voxel data"))?;
    data.resize(nbytes, 0);

    // read each file's pixels once and copy its frames into place
    let mut places: Vec<Vec<(usize, usize, usize)>> = vec![Vec::new(); scans.len()]; // file → (frame index, s, t)
    for s in 0..npos {
        for t in 0..nt {
            let f = at(s, t);
            places[f.file].push((f.index, s, t));
        }
    }
    let slopes: Vec<(f64, f64)> =
        (0..npos * nt).map(|i| (at(i % npos, i / npos).slope, at(i % npos, i / npos).inter)).collect();
    let mut copy_in = |fi: usize, px: &[u8]| -> Result<(), String> {
        let sc_ = &scans[fi];
        for &(k, s, t) in &places[fi] {
            let dst0 = (t * npos + s) * plane;
            for j in 0..rows {
                // source row j of frame/tile k
                let src_row = match sc_.mosaic {
                    Some((_, side)) => {
                        let (br, bc) = (k / side, k % side);
                        ((br * rows + j) * sc_.cols + bc * cols) * in_size
                    }
                    None => ((k * rows + j) * cols) * in_size,
                };
                let src = px
                    .get(src_row..src_row + cols * in_size)
                    .ok_or_else(|| format!("{}: pixel data ends early (frame {k}, row {j})", sc_.path.display()))?;
                let dst = (dst0 + j * cols) * out_type.size();
                if out_type == dtype {
                    data[dst..dst + cols * in_size].copy_from_slice(src);
                } else {
                    let (m, b) = slopes[t * npos + s];
                    for i in 0..cols {
                        let raw = decode(&src[i * in_size..(i + 1) * in_size], dtype);
                        let v = (raw * m + b) as f32;
                        data[dst + 4 * i..dst + 4 * i + 4].copy_from_slice(&v.to_ne_bytes());
                    }
                }
            }
        }
        Ok(())
    };
    // each file's pixels, read (and decoded) once: on threads natively, the main thread copying them into place as
    // they come (a bounded queue, so only a few files' pixels are held at once)
    let todo: Vec<usize> = (0..scans.len()).filter(|&i| !places[i].is_empty()).collect();
    #[cfg(not(target_arch = "wasm32"))]
    {
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 16).min(todo.len().max(1));
        let next = std::sync::atomic::AtomicUsize::new(0);
        let (tx, rx) = crossbeam_channel::bounded::<(usize, Result<Vec<u8>, String>)>(threads * 2);
        std::thread::scope(|sc| -> Result<(), String> {
            let (todo, scans, next) = (&todo, &scans, &next);
            for _ in 0..threads {
                let tx = tx.clone();
                sc.spawn(move || {
                    loop {
                        let k = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(&fi) = todo.get(k) else { break };
                        if tx.send((fi, file_pixels(&scans[fi], counter))).is_err() {
                            break; // the main thread stopped at an error
                        }
                    }
                });
            }
            drop(tx);
            for (fi, px) in rx {
                copy_in(fi, &px?)?;
            }
            Ok(())
        })?;
    }
    #[cfg(target_arch = "wasm32")]
    for &fi in &todo {
        copy_in(fi, &file_pixels(&scans[fi], counter)?)?;
    }

    // header
    let mut fields = first.attrs.clone();
    let nfiles = places.iter().filter(|l| !l.is_empty()).count();
    let layout = match (first.mosaic, first.frames.len() > 1 && first.mosaic.is_none()) {
        (Some((n, _)), _) => format!("Siemens mosaic, {n} slices per file"),
        (None, true) => "enhanced (multi-frame)".to_string(),
        _ => "one image per file".to_string(),
    };
    fields.push(("Files".into(), format!("{nfiles} ({layout})")));
    let echoes: Vec<f64> = {
        let mut e: Vec<f64> = (0..nt).map(|t| at(0, t).echo).collect();
        e.dedup();
        e
    };
    if echoes.len() > 1 {
        fields.push(("Volumes".into(), format!("{nt} ({} echoes)", echoes.len())));
    }
    if varying {
        fields.push(("Rescale".into(), "differs between images: values stored as float32".into()));
    }
    if uneven {
        fields.push(("Warning".into(), "slice positions are unevenly spaced".into()));
    }
    if other_stacks {
        fields.push(("Note".into(), "the series has images in other orientations, not shown".into()));
    }
    if scans.iter().any(|s| s.series == series && s.lossy) {
        fields.push(("Lossy".into(), "compressed with a loss: values are not exactly the scanner's".into()));
    }
    let descrip = fields.iter().find(|(k, _)| k == "SeriesDescription").map(|(_, v)| v.clone()).unwrap_or_default();
    let mut dim = [3i64, cols as i64, rows as i64, npos as i64, 1, 1, 1, 1];
    if nt > 1 {
        dim[0] = 4;
        dim[4] = nt as i64;
    }
    let tr = if nt > 1 && echoes.len() <= 1 { first.tr.map(|ms| ms / 1000.0).unwrap_or(0.0) } else { 0.0 };
    let (scl_slope, scl_inter) = if varying || dtype.is_color() { (0.0, 0.0) } else { (slope, inter) };
    let header = Header {
        version: 0,
        source: Source::Dicom,
        big_endian: cfg!(target_endian = "big"),
        magic: "DICM".into(),
        dim,
        datatype: out_type.code(),
        bitpix: (out_type.size() * 8) as i16,
        pixdim: [1.0, sc, sr, norm(z), tr, 0.0, 0.0, 0.0],
        scl_slope,
        scl_inter,
        xyzt_units: 2 | 8, // mm, s
        descrip: descrip.chars().take(80).collect(),
        sform_code: 1,
        srow,
        fields,
        ..Header::default()
    };

    // gradient table: one b-value / direction per volume, directions into the voxel frame
    let gradients = (0..nt).any(|t| at(0, t).bvalue.is_some()).then(|| {
        let m = [unit(cols_lps[0]), unit(cols_lps[1]), unit(cols_lps[2])];
        // the columns are near-orthonormal; their inverse is the transpose
        let det_positive = gradients::det_positive(&srow);
        let bvals: Vec<f64> = (0..nt).map(|t| at(0, t).bvalue.unwrap_or(0.0)).collect();
        let bvecs: Vec<[f64; 3]> = (0..nt)
            .map(|t| match at(0, t).gradient {
                Some(g) if norm(g) > 1e-6 => {
                    let v = [dot(m[0], g), dot(m[1], g), dot(m[2], g)];
                    gradients::fsl_to_voxel(unit(v), det_positive)
                }
                _ => [0.0; 3],
            })
            .collect();
        let has_dirs = (0..nt).any(|t| at(0, t).gradient.is_some());
        let mut g = Gradients::new(bvals, has_dirs.then_some(bvecs));
        g.sources = vec![image.to_path_buf()];
        g
    });
    Ok(Series { header, data, gradients })
}

/// A file's pixel data, native endian: as stored, or decoded (all its frames, one after another; a mosaic is one).
fn file_pixels(s: &Scanned, counter: &Arc<AtomicU64>) -> Result<Vec<u8>, String> {
    let ctx = |e: String| format!("{}: {e}", s.path.display());
    let obj = open_dicom(&s.path, counter, false).map_err(ctx)?;
    let Some(decoder) = pixel_decoder(&s.transfer_syntax).map_err(ctx)? else {
        return el(&obj, PIXEL_DATA)
            .ok_or_else(|| ctx("no pixel data".into()))?
            .to_bytes()
            .map(|b| b.into_owned())
            .map_err(|e| ctx(format!("pixel data: {e}")));
    };
    let mut px = Vec::new();
    decoder
        .decode(&obj, &mut px)
        .map_err(|e| ctx(format!("decoding {}: {e}", transfer_syntax_name(&s.transfer_syntax))))?;
    // decoders write little endian, and leave signed values below Bits Allocated unextended (JPEG codes the stored
    // bits' pattern as unsigned): extend their sign bit (values already extended stay as they are)
    let size = (s.bits as usize).div_ceil(8);
    if s.signed && s.bits_stored < s.bits {
        let shift = s.bits - s.bits_stored;
        match size {
            1 => px.iter_mut().for_each(|b| *b = (((*b << shift) as i8) >> shift) as u8),
            2 => px.as_chunks_mut::<2>().0.iter_mut().for_each(|c| {
                *c = (((u16::from_le_bytes(*c) << shift) as i16) >> shift).to_le_bytes();
            }),
            4 => px.as_chunks_mut::<4>().0.iter_mut().for_each(|c| {
                *c = (((u32::from_le_bytes(*c) << shift) as i32) >> shift).to_le_bytes();
            }),
            _ => {}
        }
    }
    if cfg!(target_endian = "big") && size > 1 {
        px.chunks_exact_mut(size).for_each(|c| c.reverse());
    }
    Ok(px)
}

fn decode(b: &[u8], t: DType) -> f64 {
    match t {
        DType::U8 => b[0] as f64,
        DType::I8 => b[0] as i8 as f64,
        DType::U16 => u16::from_ne_bytes([b[0], b[1]]) as f64,
        DType::I16 => i16::from_ne_bytes([b[0], b[1]]) as f64,
        DType::U32 => u32::from_ne_bytes(b.try_into().unwrap()) as f64,
        DType::I32 => i32::from_ne_bytes(b.try_into().unwrap()) as f64,
        _ => 0.0,
    }
}

/// One file per series among `files` (the first by name), for listing a folder: series in the order of their
/// series number. Files that aren't DICOM are left out.
pub fn one_per_series(files: &[PathBuf]) -> Vec<PathBuf> {
    let dir = files.first().and_then(|p| p.parent()).unwrap_or(Path::new("."));
    series_in(dir, files).into_iter().filter_map(|g| g.files.into_iter().next()).collect()
}
