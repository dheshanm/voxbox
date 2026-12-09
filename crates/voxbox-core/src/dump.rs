//! `--dump`: what voxbox read from a file, as text or JSON (no TUI). For debugging, bug reports and scripts.

use std::fmt::Write;

use serde_json::{Value, json};

use crate::vol::Volume;

/// Percentiles of volume 0's non-zero voxels that both dumps report.
pub const PCTS: [f64; 9] = [0.01, 0.02, 0.05, 0.5, 0.95, 0.98, 0.99, 0.995, 0.999];

/// `0.995` → `p99.5`.
fn pct_name(p: f64) -> String {
    format!("p{}", p * 100.0)
}

pub fn dump(v: &Volume) -> String {
    let h = &v.hdr;
    let c = &v.canon;
    let mut s = String::new();
    let _ = writeln!(s, "file        {}", v.path.display());
    let fmt = h.format_name();
    let endian = if h.big_endian { "big" } else { "little" };
    let _ = writeln!(s, "format      {fmt}, magic {:?}, {endian} endian, sizeof_hdr {}", h.magic, h.sizeof_hdr);
    let _ = writeln!(s, "dim         {:?}", h.dim);
    let _ = writeln!(s, "pixdim      {:?}", h.pixdim);
    let _ = writeln!(s, "units       space {:?}, time {:?}", h.space_unit(), h.time_unit());
    let _ = writeln!(s, "datatype    {} ({}), bitpix {}", v.dtype.name(), h.datatype, h.bitpix);
    let _ = writeln!(s, "vox_offset  {}", h.vox_offset);
    let _ = writeln!(s, "scl         slope {} inter {}", h.scl_slope, h.scl_inter);
    let _ = writeln!(s, "cal         min {} max {}", h.cal_min, h.cal_max);
    let _ = writeln!(s, "qform_code  {}  quatern {:?} offset {:?}", h.qform_code, h.quatern, h.qoffset);
    let _ = writeln!(s, "sform_code  {}", h.sform_code);
    for r in &h.srow {
        let _ = writeln!(s, "            {:>10.4} {:>10.4} {:>10.4} {:>10.4}", r[0], r[1], r[2], r[3]);
    }
    let _ = writeln!(s, "intent      code {} name {:?} p {:?}", h.intent_code, h.intent_name, h.intent_p);
    let _ = writeln!(
        s,
        "slice       code {} start {} end {} duration {} dim_info {:#04x}",
        h.slice_code, h.slice_start, h.slice_end, h.slice_duration, h.dim_info
    );
    let _ = writeln!(s, "descrip     {:?}", h.descrip);
    let _ = writeln!(s, "aux_file    {:?}", h.aux_file);
    for e in &h.extensions {
        let _ = writeln!(s, "extension   code {} ({} bytes)", e.code, e.data.len());
    }
    for (k, val) in &h.fields {
        let _ = writeln!(s, "field       {k}: {val}");
    }
    let _ = writeln!(s);
    let _ = writeln!(s, "affine      from {}", c.source.name());
    for r in &c.affine {
        let _ = writeln!(s, "            {:>10.4} {:>10.4} {:>10.4} {:>10.4}", r[0], r[1], r[2], r[3]);
    }
    let _ = writeln!(
        s,
        "orientation {} -> RAS, obliquity {:.2}°{}",
        c.code(),
        c.obliquity,
        if c.oblique { " (shown on nearest axes)" } else { "" }
    );
    let _ = writeln!(
        s,
        "canonical   dims {:?} spacing {:?} from voxel axes {:?} flipped {:?}",
        c.dims, c.spacing, c.src, c.flip
    );
    let _ = writeln!(s, "volumes     {}", v.nt);
    let _ = writeln!(s, "data        {} bytes", v.bytes());
    let _ = writeln!(
        s,
        "vol 0       min {} max {}, display range ({}) {} … {}",
        v.minmax.0,
        v.minmax.1,
        crate::vol::display_pct_label(),
        v.range.0,
        v.range.1
    );
    let q = v.percentiles(0, &PCTS, true);
    let q: Vec<String> = PCTS.iter().zip(&q).map(|(p, x)| format!("{}={x}", pct_name(*p))).collect();
    let _ = writeln!(s, "vol 0 ≠0    {}", q.join(" "));
    if let Some(g) = &v.gradients {
        let files: Vec<String> = g.sources.iter().map(|p| p.display().to_string()).collect();
        let dirs = if g.bvecs.is_some() { ", with directions" } else { "" };
        let _ = writeln!(s);
        if g.has_bvals() {
            let _ = writeln!(s, "gradients   {} shells: {}{dirs}", g.shells.len(), g.shells_label());
        } else {
            let _ = writeln!(s, "gradients   no b-values{dirs}");
        }
        for f in files {
            let _ = writeln!(s, "            {f}");
        }
        for e in &g.errors {
            let _ = writeln!(s, "            error: {e}");
        }
    }
    s
}

/// The same as `dump`, as one JSON object (`--dump --json`). Non-finite numbers become `null`.
pub fn json(v: &Volume) -> Value {
    let h = &v.hdr;
    let c = &v.canon;
    let pcts: serde_json::Map<String, Value> =
        PCTS.iter().zip(v.percentiles(0, &PCTS, true)).map(|(p, x)| (pct_name(*p), json!(x))).collect();
    let sidecar = v.sidecar.as_ref().map(|sc| {
        json!({
            "sources": sc.sources.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
            "fields": sc.fields,
            "errors": sc.errors,
        })
    });
    let gradients = v.gradients.as_ref().map(|g| {
        json!({
            "sources": g.sources.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
            "shells": g.shells.iter().map(|(b, n)| json!({ "b": b, "volumes": n })).collect::<Vec<_>>(),
            "bvals": g.bvals,
            "bvecs": g.bvecs,
            "errors": g.errors,
        })
    });
    let mut out = json!({
        "file": v.path.display().to_string(),
        "format": {
            "name": h.format_name(),
            "version": h.version,
            "magic": h.magic,
            "endian": if h.big_endian { "big" } else { "little" },
            "sizeof_hdr": h.sizeof_hdr,
        },
        "dim": h.dim,
        "shape": &h.shape()[..h.ndim()],
        "pixdim": h.pixdim,
        "units": { "space": h.space_unit(), "time": h.time_unit() },
        "datatype": { "name": v.dtype.name(), "code": h.datatype, "bitpix": h.bitpix },
        "vox_offset": h.vox_offset,
        "scl": { "slope": h.scl_slope, "inter": h.scl_inter },
        "cal": { "min": h.cal_min, "max": h.cal_max },
        "qform": { "code": h.qform_code, "quatern": h.quatern, "offset": h.qoffset },
        "sform": { "code": h.sform_code, "srow": h.srow },
        "intent": { "code": h.intent_code, "name": h.intent_name, "p": h.intent_p },
        "slice": {
            "code": h.slice_code,
            "start": h.slice_start,
            "end": h.slice_end,
            "duration": h.slice_duration,
            "dim_info": h.dim_info,
        },
        "toffset": h.toffset,
        "descrip": h.descrip,
        "aux_file": h.aux_file,
        "extensions": h.extensions.iter().map(|e| json!({ "code": e.code, "bytes": e.data.len() })).collect::<Vec<_>>(),
        "affine": { "source": c.source.name(), "matrix": c.affine },
        "orientation": { "code": c.code(), "obliquity_deg": c.obliquity, "oblique": c.oblique },
        "canonical": { "dims": c.dims, "spacing": c.spacing, "src": c.src, "flip": c.flip },
        "volumes": v.nt,
        "data_bytes": v.bytes(),
        "vol0": {
            "min": v.minmax.0,
            "max": v.minmax.1,
            "display_range": [v.range.0, v.range.1],
            "display_percentiles": crate::vol::DISPLAY_PCT.map(pct_name),
            "percentiles": pcts,
        },
        "sidecar": sidecar,
        "gradients": gradients,
    });
    // another format's own header fields (a NRRD's), in file order
    if !h.fields.is_empty() {
        out["fields"] = h.fields.iter().map(|(k, val)| json!([k, val])).collect();
    }
    out
}
