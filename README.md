# voxbox

A quick look at a NIfTI volume without leaving the terminal: over ssh, on an HPC login node, inside a container.
Three orthogonal panes (axial, coronal, sagittal) show the slices through one shared cursor. Step through slices in
the active pane and through volumes of a 4D series. Show, hide or maximise panes.

![voxbox showing a synthetic head phantom](docs/screenshot.png)

```sh
voxbox sub-01_T1w.nii.gz
voxbox sub-01_task-rest_bold.nii.gz      # ← → step through volumes
voxbox --dump img.nii                    # header + derived orientation as text, no TUI
```

Images are drawn with truecolor half blocks (`▀`, two pixels per cell), which work in any terminal and inside tmux.
Terminals that don't advertise truecolor (Apple Terminal, many ssh sessions) automatically get the xterm-256 gray
ramp instead. Force either with `--color truecolor` or `--color 256`.

## Keys

| Key | Action |
|---|---|
| `Tab` / `Shift-Tab` | next / previous pane |
| `1` `2` `3` | focus Axial / Coronal / Sagittal (shows it if hidden) |
| `↑` `↓` / `k` `j` | next / previous slice in the active pane |
| `PgUp` `PgDn`, `Home` `End` | ±10 slices; first / last slice |
| `←` `→` / `h` `l`, `[` `]` | previous / next volume; ±10 volumes |
| `x` / `X` | hide the active pane / show all panes |
| `z` / `Enter` | maximise / restore the active pane |
| `+` | toggle the crosshair |
| `?` | help |
| `q` / `Esc` / `Ctrl-C` | quit |

## What it shows

- **Orientation.** The volume is shown in RAS+ space. It uses the sform if set, else the qform, else pixdim. The
  voxel axes are permuted and flipped to the nearest canonical axes, with no resampling.
  - Oblique acquisitions are flagged in the header with their tilt (e.g. `oblique 12°`).
  - Axial is seen from Superior (anterior up), coronal from Anterior, and sagittal from the Right (nose to the
    right).
  - The default is neurological convention: the subject's left is on screen left.
- **Aspect.** Voxel size (mm) is honoured, so anisotropic voxels look right. If images look squashed with your
  font, adjust `--cell-aspect` (cell height / width, default 2).
- **Window.** The display range runs from the 2nd to the 99.5th percentile of the first volume's non-zero
  voxels.
- **Downsampling.** When an image is larger than its pane, each terminal pixel averages the voxels it covers.
  That keeps a 0.8 mm T1 from aliasing into speckle.
- **Status line.** Shows the voxel index (as stored in the file), world mm, and the value under the cursor
  (`scl_slope`/`scl_inter` applied).
- **Layout.** voxbox picks a row, column or 2×2 grid (with an info cell) for the panes, whichever shows the most
  image.

**Formats.** voxbox reads `.nii`, `.hdr`/`.img` pairs (NIfTI-1, NIfTI-2, Analyze 7.5), either endianness, any of
them gzipped. It handles all the usual datatypes:
- integer types from 8 to 64 bits, `float32` and `float64`
- complex types, shown as magnitude
- RGB, shown as luminance

Dimensions 5–7 are flattened into the volume axis. Voxels stay in their stored type, so a 4D series takes its
on-disk (uncompressed) size in memory, and large files load in the background with a progress bar.

## Install

```sh
cargo install --path .
```

For a cluster or server, build a static Linux binary on any machine (macOS included) and copy it over. It needs no
glibc, Docker or C cross-toolchain: `.cargo/config.toml` links the musl targets with Rust's bundled `rust-lld`.

```sh
rustup target add x86_64-unknown-linux-musl         # or aarch64-unknown-linux-musl
cargo build --release --target x86_64-unknown-linux-musl
scp target/x86_64-unknown-linux-musl/release/voxbox cluster:~/bin/
```

## Roadmap

- **Metadata.** A header panel (`i`) and the BIDS JSON sidecar (`J`) as a scrollable tree.
- **Display.** Colormaps, window/level keys, and a radiological toggle.
- **Mouse.** Click to place the cursor, scroll to step.
- **Graphics.** Opt-in kitty/sixel/iTerm2 rendering (`--graphics`) for full resolution.
- **4D extras.** Cine playback and a time-series sparkline at the cursor.
- **More.** Overlays and label maps, `--snapshot` (print a static ortho view and exit), and musl release builds.

## Development

```sh
cargo test                                               # reader/orientation tests + insta frame snapshots
cargo clippy --all-targets
cargo run --release --example synth -- scratch           # phantom_t1.nii.gz, phantom_bold.nii.gz (4D)
cargo run -- scratch/phantom_t1.nii.gz
FILE=scratch/phantom_bold.nii.gz KEYS="3 z Right" cargo run --example peek   # one frame as text
FILE=scratch/phantom_t1.nii.gz scripts/shot.sh /tmp/frame.png                # one frame as PNG (headless Chrome)
```

To check against your own data (any directory tree of NIfTI files; nothing is copied):

```sh
VOXBOX_DATA=/path/to/bids cargo test --release --test real -- --nocapture
```

`tests/vol.rs` writes the same synthetic anatomy in seven storage variants and checks that every one canonicalises
to the identical RAS volume, with the left marker on the correct side of the screen:
- RAS, LAS, LPS, permuted axes, and flipped axes
- NIfTI-1 and NIfTI-2
- little and big endian
- single files and `.hdr`/`.img` pairs, gzipped and plain

Released into the public domain ([Unlicense](LICENSE)).
