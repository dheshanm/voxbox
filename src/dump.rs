//! `--dump`: what voxbox read from a file, as text (no TUI). For debugging and bug reports.

use std::fmt::Write;

use crate::vol::Volume;

pub fn dump(v: &Volume) -> String {
    let h = &v.hdr;
    let c = &v.canon;
    let mut s = String::new();
    let _ = writeln!(s, "file        {}", v.path.display());
    let fmt = if h.version == 0 { "Analyze 7.5".to_string() } else { format!("NIfTI-{}", h.version) };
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
    let ps = [0.01, 0.02, 0.05, 0.5, 0.95, 0.98, 0.99, 0.995, 0.999];
    let q = v.percentiles(0, &ps, true);
    let q: Vec<String> = ps.iter().zip(&q).map(|(p, x)| format!("p{}={x}", p * 100.0)).collect();
    let _ = writeln!(s, "vol 0 ≠0    {}", q.join(" "));
    s
}
