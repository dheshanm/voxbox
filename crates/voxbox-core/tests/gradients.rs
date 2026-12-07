//! Diffusion gradient tables: parsing `.bval` / `.bvec`, shells, and finding them next to an image.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use voxbox_core::vol::gradients::{self, Gradients, nominal, parse_bvals, parse_bvecs};
use voxbox_core::vol::synth::{self, Spec};
use voxbox_core::vol::{DType, Volume};

/// A 4D image `name` with `nt` volumes and the given affine.
fn image(dir: &Path, name: &str, nt: usize, affine: voxbox_core::vol::orient::Affine) -> PathBuf {
    let s = Spec::new([6, 7, 8, nt], DType::I16, affine);
    synth::write(&dir.join(name), &s, |x, _, _, t| (x + t) as f64).unwrap()
}

fn ras() -> voxbox_core::vol::orient::Affine {
    synth::diag([6, 7, 8], [2.0, 2.0, 2.0])
}

fn open(p: &Path) -> Volume {
    Volume::open(p, &Arc::new(AtomicU64::new(0))).unwrap()
}

#[test]
fn bvals_parse_whatever_the_whitespace() {
    assert_eq!(parse_bvals("0 1000 2000").unwrap(), [0.0, 1000.0, 2000.0], "no trailing newline");
    assert_eq!(parse_bvals("0\t1000  2000 \n").unwrap(), [0.0, 1000.0, 2000.0]);
    assert_eq!(parse_bvals("5\n1495.5\n3e3\n").unwrap(), [5.0, 1495.5, 3000.0], "one per line");
    assert!(parse_bvals("0 abc 2000").unwrap_err().contains("abc"));
    assert!(parse_bvals("0 nan").is_err());
    assert!(parse_bvals(" \n").is_err());
}

#[test]
fn bvecs_parse_as_three_rows_or_three_columns() {
    let rows = parse_bvecs("0 1 0 0.5\n0 0 1 0.5\n0 0 0 -0.7").unwrap();
    assert_eq!(rows, [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.5, 0.5, -0.7]]);
    let cols = parse_bvecs("0 0 0\n1 0 0\n\n0 1 0\n0.5 0.5 -0.7\n").unwrap();
    assert_eq!(cols, rows, "one direction per line");
    assert!(parse_bvecs("0 1\n0 0 1\n0 0").is_err(), "ragged rows");
    assert!(parse_bvecs("0 1 0 0\n0 0 1 0\n").is_err(), "two rows");
    assert!(parse_bvecs("0 x 0\n0 0 1\n0 0 0\n").is_err());
    assert!(parse_bvecs("").is_err());
}

#[test]
fn shells_group_jittered_values() {
    // the stored values of real scanner files
    for (b, shell) in [(0.0, 0), (5.0, 0), (50.0, 0), (195.0, 200), (200.0, 200), (495.0, 500), (505.0, 500)] {
        assert_eq!(nominal(b), shell, "b={b}");
    }
    for b in [1485.0, 1490.0, 1495.0, 1500.0, 1505.0] {
        assert_eq!(nominal(b), 1500, "b={b}");
    }
    for b in [2980.0, 2985.0, 2995.0, 3000.0, 3005.0, 3010.0] {
        assert_eq!(nominal(b), 3000, "b={b}");
    }
    let g = Gradients::new(vec![5.0, 1490.0, 2995.0, 1505.0, 5.0, 3005.0, 1500.0], None);
    assert_eq!(g.shells, [(0, 2), (1500, 3), (3000, 2)]);
    assert_eq!(g.shell, [0, 1, 2, 1, 0, 2, 1]);
    assert_eq!(g.shells_label(), "b0×2 · 1500×3 · 3000×2");
    assert!(g.is_b0(0) && !g.is_b0(1) && !g.is_b0(99));
    assert_eq!(g.bmax(), 3005.0);
}

#[test]
fn found_next_to_the_image_and_stored_on_the_volume() {
    let d = tempfile::tempdir().unwrap();
    let p = image(d.path(), "sub-01_dwi.nii", 3, ras());
    assert!(open(&p).gradients.is_none(), "no table: nothing");
    std::fs::write(d.path().join("sub-01_dwi.bval"), "0 1000 2000").unwrap();
    std::fs::write(d.path().join("sub-01_dwi.bvec"), "0 1 0\n0 0 1\n0 0 0\n").unwrap();
    // another image's table is not this one's
    std::fs::write(d.path().join("sub-02_dwi.bval"), "0 0 0").unwrap();
    let v = open(&p);
    let g = v.gradients.as_ref().unwrap();
    assert_eq!(g.bvals, [0.0, 1000.0, 2000.0]);
    assert_eq!(g.bvecs.as_deref(), Some(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]][..]));
    assert_eq!(g.sources.len(), 2);
    assert!(g.errors.is_empty(), "{:?}", g.errors);
    // gzipped images share the stem
    let gz = d.path().join("sub-01_dwi.nii.gz");
    assert_eq!(gradients::find(&gz, 3).unwrap().bvals.len(), 3);
    // any name works: it is the files that count, not a `_dwi` suffix
    let q = image(d.path(), "scan.nii", 2, ras());
    std::fs::write(d.path().join("scan.bval"), "0 700\n").unwrap();
    let v = open(&q);
    let g = v.gradients.as_ref().unwrap();
    assert_eq!(g.shells, [(0, 1), (700, 1)]);
    assert!(g.bvecs.is_none() && g.errors.is_empty(), "a .bval alone is fine");
}

#[test]
fn tables_that_do_not_fit_are_reported_not_fatal() {
    let d = tempfile::tempdir().unwrap();
    let p = image(d.path(), "a_dwi.nii", 3, ras());
    std::fs::write(d.path().join("a_dwi.bval"), "0 1000 2000 3000").unwrap();
    std::fs::write(d.path().join("a_dwi.bvec"), "0 1 0\n0 0 1\n0 0 0\n").unwrap();
    let v = open(&p);
    let g = v.gradients.as_ref().unwrap();
    assert!(!g.has_bvals() && g.shells.is_empty(), "wrong length: not used");
    assert_eq!(g.errors, ["a_dwi.bval: 4 b-values for 3 volumes"]);
    assert_eq!(g.bvecs.as_ref().map(Vec::len), Some(3), "the directions still fit");

    std::fs::write(d.path().join("a_dwi.bval"), "0 1000 2000").unwrap();
    std::fs::write(d.path().join("a_dwi.bvec"), "0 1\n0 0\n0 0\n").unwrap();
    let v = open(&p);
    let g = v.gradients.as_ref().unwrap();
    assert_eq!(g.bvals.len(), 3, "the b-values survive a bad .bvec");
    assert!(g.bvecs.is_none());
    assert_eq!(g.errors, ["a_dwi.bvec: 2 directions for 3 volumes"]);

    std::fs::write(d.path().join("a_dwi.bvec"), "what\n").unwrap();
    let v = open(&p);
    let g = v.gradients.as_ref().unwrap();
    assert!(g.errors[0].starts_with("a_dwi.bvec: not a number"), "{:?}", g.errors);
}

#[test]
fn directions_follow_the_displayed_axes() {
    let d = tempfile::tempdir().unwrap();
    let table = |stem: &str| {
        std::fs::write(d.path().join(format!("{stem}.bval")), "0 1000 1000 1000 1000").unwrap();
        // b0, then along voxel x, y, z, and a diagonal
        std::fs::write(d.path().join(format!("{stem}.bvec")), "0 -1 0 0 0.6\n0 0 1 0 0\n0 0 0 2 0.8\n").unwrap();
    };
    // the axis each direction lies along, in the displayed (R, A, S) axes; signs are checked elsewhere
    let axis = |v: &Volume, t: usize| v.gradient_canon(t).map(|g| g.map(f64::abs));
    // voxel axes = world axes (LAS)
    table("las");
    let v = open(&image(d.path(), "las.nii", 5, synth::diag([6, 7, 8], [-2.0, 2.0, 2.0])));
    assert_eq!(axis(&v, 0), None, "b0 has no direction");
    assert!(close(axis(&v, 1).unwrap(), [1.0, 0.0, 0.0]));
    assert!(close(axis(&v, 2).unwrap(), [0.0, 1.0, 0.0]));
    assert!(close(axis(&v, 3).unwrap(), [0.0, 0.0, 1.0]), "normalised");
    assert!(close(axis(&v, 4).unwrap(), [0.6, 0.0, 0.8]));
    assert_eq!(axis(&v, 5), None);
    // voxel x runs along world z (S), voxel y along world x (R), voxel z along world y (A)
    table("perm");
    let affine = [[0.0, 2.0, 0.0, 0.0], [0.0, 0.0, 2.0, 0.0], [2.0, 0.0, 0.0, 0.0]];
    let v = open(&image(d.path(), "perm.nii", 5, affine));
    assert_eq!(v.canon.src, [1, 2, 0]);
    assert!(close(axis(&v, 1).unwrap(), [0.0, 0.0, 1.0]), "voxel x is superior–inferior");
    assert!(close(axis(&v, 2).unwrap(), [1.0, 0.0, 0.0]), "voxel y is left–right");
    assert!(close(axis(&v, 3).unwrap(), [0.0, 1.0, 0.0]), "voxel z is anterior–posterior");
    // without a table, or without directions
    let v = open(&image(d.path(), "plain.nii", 5, ras()));
    assert_eq!(axis(&v, 1), None);
}

#[test]
fn fsl_vectors_are_negated_in_x_for_right_handed_images() {
    use voxbox_core::vol::orient::det;
    assert_eq!(gradients::fsl_to_voxel([0.6, 0.8, 0.0], true), [-0.6, 0.8, 0.0]);
    assert_eq!(gradients::fsl_to_voxel([0.6, 0.8, 0.0], false), [0.6, 0.8, 0.0]);
    assert!(det(&ras()) > 0.0);
    assert!(det(&synth::diag([6, 7, 8], [-2.0, 2.0, 2.0])) < 0.0);
}

/// A 3-volume image with affine `affine` and the table b = 0, 1000, 1000, with directions `g1` and `g2` (as stored).
fn dwi(dir: &Path, name: &str, affine: voxbox_core::vol::orient::Affine, g1: [f64; 3], g2: [f64; 3]) -> Volume {
    let p = image(dir, &format!("{name}.nii"), 3, affine);
    std::fs::write(dir.join(format!("{name}.bval")), "0 1000 1000").unwrap();
    let rows: Vec<String> = (0..3).map(|a| format!("0 {} {}", g1[a], g2[a])).collect();
    std::fs::write(dir.join(format!("{name}.bvec")), rows.join("\n")).unwrap();
    open(&p)
}

fn close(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-9)
}

#[test]
fn directions_come_out_in_the_displayed_axes_whatever_the_storage() {
    let d = tempfile::tempdir().unwrap();
    // FSL stores the same numbers for the same physical direction whether the image is stored RAS or LAS: here
    // world (0.6, 0.8, 0) (towards right and anterior) and world (0, 0, 2) (superior; not unit length)
    let las = synth::diag([6, 7, 8], [-2.0, 2.0, 2.0]);
    for (name, affine) in [("ras", ras()), ("las", las)] {
        let v = dwi(d.path(), name, affine, [-0.6, 0.8, 0.0], [0.0, 0.0, 2.0]);
        assert_eq!(v.gradient_canon(0), None, "{name}: b0");
        assert!(close(v.gradient_canon(1).unwrap(), [0.6, 0.8, 0.0]), "{name}: {:?}", v.gradient_canon(1));
        assert!(close(v.gradient_canon(2).unwrap(), [0.0, 0.0, 1.0]), "{name}: normalised");
    }
    // a voxel grid stored A-S-R (axes permuted): the vector is permuted like the image
    let mut asr = [[0.0; 4]; 3];
    (asr[1][0], asr[2][1], asr[0][2]) = (2.0, 2.0, 2.0);
    let v = dwi(d.path(), "asr", asr, [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
    assert!(voxbox_core::vol::orient::det(&asr) > 0.0);
    // voxel x is anterior (FSL negates it for this right-handed grid; the axis is what matters), voxel z is right
    assert!(close(v.gradient_canon(1).unwrap().map(f64::abs), [0.0, 1.0, 0.0]));
    assert!(close(v.gradient_canon(2).unwrap(), [1.0, 0.0, 0.0]));
}

#[test]
fn the_compass_shows_the_axis_on_screen() {
    use voxbox_core::render::Plane;
    use voxbox_core::ui::gradients::{THROUGH_PLANE, axis_glyph, in_plane};
    for (deg, ch) in [(0.0, '─'), (22.0, '─'), (23.0, '╱'), (45.0, '╱'), (90.0, '│'), (135.0, '╲'), (158.0, '─')]
    {
        let r: f64 = f64::to_radians(deg);
        assert_eq!(axis_glyph(r.cos(), r.sin()), ch, "{deg}°");
        assert_eq!(axis_glyph(-r.cos(), -r.sin()), ch, "{deg}° + 180°: the same axis");
    }
    assert_eq!(axis_glyph(THROUGH_PLANE - 0.01, 0.0), '⊙', "mostly through the plane");
    assert_eq!(axis_glyph(THROUGH_PLANE, 0.0), '─');
    let d = tempfile::tempdir().unwrap();
    let v = dwi(d.path(), "c", ras(), [-0.6, 0.8, 0.0], [0.0, 0.0, 1.0]);
    // world (0.6, 0.8, 0): up and to the right on the axial view, to the left in radiological view
    let ax = in_plane(&v, 1, Plane::Axial, false).unwrap();
    assert_eq!(axis_glyph(ax.0, ax.1), '╱');
    let ax = in_plane(&v, 1, Plane::Axial, true).unwrap();
    assert_eq!(axis_glyph(ax.0, ax.1), '╲');
    // the sagittal view is not mirrored: anterior is to the right
    for radiological in [false, true] {
        let (x, y) = in_plane(&v, 1, Plane::Sagittal, radiological).unwrap();
        assert!(close([x, y, 0.0], [0.8, 0.0, 0.0]));
    }
    let (x, y) = in_plane(&v, 1, Plane::Coronal, false).unwrap();
    assert_eq!(axis_glyph(x, y), '─', "60% of it in the coronal plane");
    // superior: through the axial plane, vertical on the others
    let ax = in_plane(&v, 2, Plane::Axial, false).unwrap();
    assert_eq!(axis_glyph(ax.0, ax.1), '⊙');
    let co = in_plane(&v, 2, Plane::Coronal, false).unwrap();
    assert_eq!(axis_glyph(co.0, co.1), '│');
    assert_eq!(in_plane(&v, 0, Plane::Axial, false), None, "b0");
    // the text: glyph and in-plane share, the glyph alone when narrow, nothing when narrower still
    use voxbox_core::ui::gradients::compass;
    let text = |w: usize| compass(&v, 1, Plane::Coronal, false, w).map(|l| l.to_string());
    assert_eq!(text(10).as_deref(), Some(" g ─ 60% "));
    assert_eq!(text(8).as_deref(), Some(" g ─ "));
    assert_eq!(text(4), None);
    assert_eq!(compass(&v, 0, Plane::Coronal, false, 99), None, "b0");
}
