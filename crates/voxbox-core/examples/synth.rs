//! Write synthetic phantom volumes for trying voxbox without data (and for screenshots):
//!
//!   cargo run --release --example synth -- DIR
//!
//! DIR/phantom_t1.nii.gz   160×192×160, 1 mm, int16, stored LAS (FSL's usual radiological order)
//! DIR/phantom_bold.nii.gz 64×64×36×40, 3×3×4 mm, float32, RAS, TR 2 s; a blob at the back pulses with time
//! DIR/phantom_bold.json    a BIDS-style sidecar for it (synthetic values)
//! DIR/phantom_dwi.nii.gz  48×48×30×34, 2.5 mm, int16, LAS; three shells, signal falling with the b-value
//! DIR/phantom_dwi.bval, .bvec   its gradient table (FSL format)

use std::path::PathBuf;

use voxbox_core::vol::DType;
use voxbox_core::vol::synth::{self, Spec};

fn main() -> std::io::Result<()> {
    let dir = PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| ".".into()));
    std::fs::create_dir_all(&dir)?;
    let mut t1 = Spec::new([160, 192, 160, 1], DType::I16, synth::diag([160, 192, 160], [-1.0, 1.0, 1.0]));
    t1.gzip = true;
    t1.descrip = "voxbox phantom T1".into();
    println!("{}", synth::write_phantom(&dir.join("phantom_t1.nii.gz"), &t1)?.display());
    let mut bold = Spec::new([64, 64, 36, 40], DType::F32, synth::diag([64, 64, 36], [3.0, 3.0, 4.0]));
    bold.gzip = true;
    bold.descrip = "voxbox phantom BOLD".into();
    println!("{}", synth::write_phantom(&dir.join("phantom_bold.nii.gz"), &bold)?.display());
    let slice_timing: Vec<f64> =
        (0..36).map(|i| ((i * 7) % 36) as f64 * 2.0 / 36.0).map(|t| (t * 1e4).round() / 1e4).collect();
    let sidecar = format!(
        r#"{{
  "TaskName": "phantom",
  "Manufacturer": "voxbox",
  "ManufacturersModelName": "synthetic",
  "MagneticFieldStrength": 3,
  "RepetitionTime": 2.0,
  "EchoTime": 0.03,
  "FlipAngle": 77,
  "PhaseEncodingDirection": "j-",
  "EffectiveEchoSpacing": 0.00058,
  "TotalReadoutTime": 0.0364,
  "SliceTiming": {slice_timing:?},
  "ImageType": ["ORIGINAL", "PRIMARY", "FMRI"],
  "ConversionSoftware": "voxbox synth example"
}}
"#
    );
    std::fs::write(dir.join("phantom_bold.json"), sidecar)?;
    println!("{}", dir.join("phantom_bold.json").display());

    // a b0, then 10 directions (on a spiral over the sphere) at each of b = 1000, 2000, 3000, with a b0 between shells
    let mut table: Vec<(f64, [f64; 3])> = Vec::new();
    for (s, b) in [1000.0, 2000.0, 3000.0].into_iter().enumerate() {
        table.push((5.0, [0.0; 3]));
        for i in 0..10 {
            let z = 1.0 - (2.0 * i as f64 + 1.0) / 10.0;
            let (r, phi) = ((1.0 - z * z).sqrt(), (i as f64 + s as f64 / 3.0) * 2.399963);
            // stored values jitter around the nominal one, like a scanner's
            table.push((b + [0.0, 5.0, -10.0][i % 3], [r * phi.cos(), r * phi.sin(), z]));
        }
    }
    table.push((5.0, [0.0; 3]));
    let mut dwi = Spec::new([48, 48, 30, table.len()], DType::I16, synth::diag([48, 48, 30], [-2.5, 2.5, 2.5]));
    dwi.gzip = true;
    dwi.descrip = "voxbox phantom DWI".into();
    let p = synth::write(&dir.join("phantom_dwi.nii.gz"), &dwi, |x, y, z, t| {
        let d = [x as f64 - 23.5, y as f64 - 23.5, (z as f64 - 14.5) * 1.3];
        let r = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        if r > 20.0 { 0.0 } else { (1000.0 * (-table[t].0 * (0.0006 + 0.00002 * r)).exp()).round() }
    })?;
    println!("{}", p.display());
    let row = |v: Vec<f64>| v.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(" ");
    std::fs::write(dir.join("phantom_dwi.bval"), row(table.iter().map(|e| e.0).collect()) + "\n")?;
    let bvec: Vec<String> = (0..3).map(|a| row(table.iter().map(|e| (e.1[a] * 1e6).round() / 1e6).collect())).collect();
    std::fs::write(dir.join("phantom_dwi.bvec"), bvec.join("\n") + "\n")?;
    println!("{}", dir.join("phantom_dwi.bval").display());
    println!("{}", dir.join("phantom_dwi.bvec").display());
    Ok(())
}
