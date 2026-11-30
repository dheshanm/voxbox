//! Write synthetic phantom volumes for trying voxbox without data (and for screenshots):
//!
//!   cargo run --release --example synth -- DIR
//!
//! DIR/phantom_t1.nii.gz   160×192×160, 1 mm, int16, stored LAS (FSL's usual radiological order)
//! DIR/phantom_bold.nii.gz 64×64×36×40, 3×3×4 mm, float32, RAS, TR 2 s; a blob at the back pulses with time
//! DIR/phantom_bold.json    a BIDS-style sidecar for it (synthetic values)

use std::path::PathBuf;

use voxbox::vol::DType;
use voxbox::vol::synth::{self, Spec};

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
    Ok(())
}
