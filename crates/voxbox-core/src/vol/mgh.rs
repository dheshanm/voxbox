//! FreeSurfer MGH / MGZ (`.mgh`, `.mgz` = gzipped): read into a NIfTI-shaped `Header` with the vox2ras as sform.
//!
//! Layout (big endian): `version` (1), `width height depth nframes type dof` (i32), `goodRASflag` (i16), then, if
//! the flag is set, `xsize ysize zsize`, the direction cosines of the x, y and z voxel axes (9 × f32) and the RAS
//! of the volume centre `c_ras` (3 × f32); the data starts at byte 284, x fastest, frames last. Anything after the
//! data (TR, flip angle, TE, TI, FoV, tags) is ignored.
//!
//! vox2ras = `Mdc · diag(size)`, translated so voxel `dims / 2` lands on `c_ras` (as FreeSurfer and nibabel).

use std::io::Read;

use super::nifti::{Header, Source};

/// Header bytes before the data.
pub const HEADER_SIZE: usize = 284;

/// MGH element type → (NIfTI datatype code, bitpix).
fn datatype(t: i32) -> Option<(i16, i16)> {
    match t {
        0 => Some((2, 8)),   // MRI_UCHAR → uint8
        1 => Some((8, 32)),  // MRI_INT → int32
        3 => Some((16, 32)), // MRI_FLOAT → float32
        4 => Some((4, 16)),  // MRI_SHORT → int16
        _ => None,
    }
}

/// Is this the start of an MGH header (version 1, big endian)?
pub fn sniff(first: [u8; 4]) -> bool {
    i32::from_be_bytes(first) == 1
}

/// Parse the 284-byte header block (starting with the version) into a NIfTI-shaped header.
pub fn parse_header(b: &[u8]) -> Result<Header, String> {
    if b.len() < HEADER_SIZE {
        return Err("MGH header is truncated".into());
    }
    let i = |o: usize| i32::from_be_bytes(b[o..o + 4].try_into().unwrap());
    let f = |o: usize| f32::from_be_bytes(b[o..o + 4].try_into().unwrap()) as f64;
    let (version, width, height, depth, nframes, ty) = (i(0), i(4), i(8), i(12), i(16), i(20));
    if version != 1 {
        return Err(format!("MGH version {version} (expected 1)"));
    }
    let dims = [width, height, depth, nframes];
    if dims.iter().any(|&d| d < 1) {
        return Err(format!("MGH dimensions {width}×{height}×{depth}×{nframes}"));
    }
    let (datatype, bitpix) = datatype(ty).ok_or_else(|| format!("unsupported MGH data type {ty}"))?;
    let good_ras = i16::from_be_bytes([b[28], b[29]]) != 0;
    let (size, mdc, c_ras) = if good_ras {
        let size = [f(30), f(34), f(38)];
        // direction cosines of voxel axis j: (x_r, x_a, x_s), (y_r, …), (z_r, …)
        let mdc: [[f64; 3]; 3] = std::array::from_fn(|j| std::array::from_fn(|r| f(42 + 12 * j + 4 * r)));
        (size, mdc, [f(78), f(82), f(86)])
    } else {
        // FreeSurfer's default when there is no geometry: coronal (LIA), 1 mm, centred
        ([1.0; 3], [[-1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]], [0.0; 3])
    };
    let size = size.map(|s| if s.is_finite() && s > 0.0 { s } else { 1.0 });
    let mut srow = [[0.0; 4]; 3];
    for r in 0..3 {
        for j in 0..3 {
            srow[r][j] = mdc[j][r] * size[j];
        }
        // voxel dims/2 is at c_ras
        let centre: f64 = (0..3).map(|j| srow[r][j] * dims[j] as f64 / 2.0).sum();
        srow[r][3] = c_ras[r] - centre;
    }
    let ndim = if nframes > 1 { 4 } else { 3 };
    let mut h = Header {
        version: 1,
        source: Source::Mgh,
        big_endian: true,
        sizeof_hdr: HEADER_SIZE as i32,
        magic: "mgh".into(),
        dim: [ndim, width as i64, height as i64, depth as i64, nframes as i64, 1, 1, 1],
        datatype,
        bitpix,
        vox_offset: HEADER_SIZE as u64,
        xyzt_units: 2, // mm
        descrip: "FreeSurfer MGH".into(),
        sform_code: if good_ras { 1 } else { 0 },
        srow,
        ..Header::default()
    };
    h.pixdim = [1.0, size[0], size[1], size[2], 0.0, 0.0, 0.0, 0.0];
    Ok(h)
}

/// Read the rest of an MGH file whose first 4 bytes (`first`) were already read from `r`.
pub fn read(first: [u8; 4], r: &mut dyn Read) -> Result<(Header, Vec<u8>), String> {
    let mut block = vec![0u8; HEADER_SIZE];
    block[..4].copy_from_slice(&first);
    r.read_exact(&mut block[4..]).map_err(|e| format!("MGH header: {e}"))?;
    let h = parse_header(&block)?;
    let shape = h.shape();
    let nvox = shape.iter().try_fold(1usize, |a, &d| a.checked_mul(d)).ok_or("dimensions overflow")?;
    let nbytes = nvox.checked_mul(h.bitpix as usize / 8).ok_or("dimensions overflow")?;
    let mut data = Vec::new();
    data.try_reserve_exact(nbytes).map_err(|_| format!("cannot allocate {nbytes} bytes for the voxel data"))?;
    let got = r.take(nbytes as u64).read_to_end(&mut data).map_err(|e| format!("voxel data: {e}"))?;
    if got < nbytes {
        return Err(format!("file ends early: {got} of {nbytes} voxel bytes"));
    }
    Ok((h, data))
}
