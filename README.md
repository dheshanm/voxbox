# voxbox

A quick look at a NIfTI volume without leaving the terminal: over ssh, on an HPC login node, inside a container.
Three orthogonal panes (axial, coronal, sagittal) show the slices through one shared cursor. Step through slices in
the active pane and through volumes of a 4D series. Show or hide panes, or zoom into one with an overview
thumbnail to inspect detail at full resolution.

```sh
voxbox sub-01_T1w.nii.gz
voxbox sub-01_task-rest_bold.nii.gz      # ← → step through volumes
voxbox --dump img.nii                    # header + derived orientation as text, no TUI
voxbox --detect                          # what your terminal supports (image protocol, cell size)
```

## Image quality

voxbox uses one of two renderers and picks the better one your terminal supports. `g` switches between them while
it runs.

- **Images (full resolution).** Used when the terminal confirms it supports the kitty, sixel or iTerm2 image
  protocol. This includes kitty, Ghostty, WezTerm, iTerm2, foot, Konsole and VS Code (see below).
  - Each slice is resampled to the exact pixel size of its pane, keeping mm proportions.
  - Enlarged voxels are shown as they are: crisp squares (nearest neighbour), for QC.
  - `s` or `--smooth` switches to bilinear interpolation. The header always says which one is active, and shows
    `bilinear` in amber.
  - When a slice is larger than its pane, each pixel has to average the voxels it covers. Zoom in until a voxel is
    at least 1 px to see them unaveraged; the zoom card says when that is the case.
  - The crosshair is drawn at screen resolution.
  - kitty images are sent zlib-compressed when the terminal supports it (kitty, Ghostty), which keeps stepping
    through slices fast, also inside tmux. `voxbox --detect` shows it as `kitty zlib`.
  - Choose a protocol with `--graphics kitty|sixel|iterm2`, or turn images off with `--graphics off`.
- **Half blocks (fallback).** Truecolor `▀` characters, two pixels per character cell. This works in any terminal,
  over plain ssh and inside tmux, but resolution is limited to the terminal grid.
  - Terminals that don't advertise truecolor (Apple Terminal, many ssh sessions) get the xterm-256 gray ramp.
  - Force either with `--color truecolor` or `--color 256`.

| Images | Half blocks |
|---|---|
| ![image renderer](docs/screenshot.png) | ![half-block renderer](docs/halfblocks.png) |

**VS Code's terminal** needs two settings for images:

```json
"terminal.integrated.gpuAcceleration": "on",
"terminal.integrated.enableImages": true
```

Images are sized in terminal cells, not pixels (iTerm2 protocol), so they always exactly fill their place, even
after the font size changes. While the window is being resized, voxbox waits until the size is stable (150 ms) and
then redraws everything once.

Without `enableImages`, voxbox uses half blocks and the help screen (`?`) says why. With GPU acceleration off,
half blocks also show thin seams between rows, because the DOM renderer draws `▀` from the font.

## Keys and mouse

| Key | Action |
|---|---|
| `Tab` / `Shift-Tab` | next / previous pane (and the metadata panel, when open) |
| `1` `2` `3` | focus Axial / Coronal / Sagittal (shows it if hidden) |
| `↑` `↓` / `k` `j` | next / previous slice in the active pane |
| `PgUp` `PgDn`, `Home` `End` | ±10 slices; first / last slice |
| `←` `→` / `h` `l`, `[` `]` | previous / next volume; ±10 volumes |
| `x` / `X` | hide the active pane / show all panes |
| `z` / `Enter` | zoom view on / off for the active pane (see [Zoom](#zoom)) |
| `+` / `-` | zoom in / out (`+` from the normal view opens zoom view at the cursor) |
| `#` | toggle the crosshair |
| `c` / `C` | next / previous colormap: gray, hot, inferno, viridis, cool-warm |
| `w` / `W` | more / less contrast (narrower / wider window) |
| `b` / `B` | brighter / darker |
| `r` | reset the window to the automatic range |
| `R` | radiological ↔ neurological convention |
| `i` | NIfTI header panel |
| `J` | JSON sidecar panel |
| `g` | images ↔ half blocks |
| `s` | crisp voxels (default) ↔ bilinear interpolation |
| `?` | help |
| `Ctrl-L` | redraw the whole screen (if the terminal ever shows leftovers) |
| `q` / `Ctrl-C` | quit (`Esc` closes the panel first) |

| Mouse | Action |
|---|---|
| click / drag in a pane | put the cursor there (the other panes follow) |
| wheel over a pane | step that pane's slices (in zoom view: zoom at the pointer) |
| right-drag | window: left/right for contrast, up/down for brightness |
| click / wheel in the panel | focus / scroll it |

Mouse capture blocks the terminal's own text selection. Start with `--no-mouse` to keep it.

## Zoom

`z` opens the zoom view for the active pane.
- **Big view:** shows the zoomed region, resampled to the full resolution of the pane.
- **Sidebar:** an **overview** of the whole slice with the shown region boxed (everything outside the box is
  dimmed), and a card with the zoom factor, the field of view in mm, the size of one voxel on screen, and the
  view centre in world mm.

![zoom view](docs/zoom.png)

| Key / mouse | Action |
|---|---|
| `+` `-`, wheel | zoom in / out ×1.25. Keys zoom around the crosshair; the wheel zooms around the pointer. |
| drag, `Shift` + arrows | pan (drag moves the image with the pointer; arrows move 10% of the view) |
| click | put the cursor there (a click without dragging) |
| click / drag on the overview | jump: centre the view there |
| wheel on the overview | step slices |
| `0` / `f` | back to the whole slice / centre the view on the cursor |
| `↑↓` `←→` | step slices and volumes while staying zoomed |
| `Tab` `1` `2` `3` | zoom another plane (each plane keeps its own zoom and position) |
| `z` / `Esc` | back to all panes |

Zoom runs from ×1 (the whole slice) up to ×64, or until 4 voxels span the view, whichever comes first. Panning
stops at the slice edges. Voxels are shown crisp (nearest neighbour); `s` interpolates. The zoom card says `raw voxels`, `bilinear`, or
`averaged` (voxels smaller than a pixel). The
sidebar hides in terminals narrower than 70 columns.

## Metadata

`i` and `J` open a panel on the right. While it has focus, `↑↓ PgUp PgDn Home End` scroll it. `Tab` moves focus back
to the panes and `Esc` closes the panel.

![sidecar panel](docs/metadata.png)

- **Header (`i`).** Shows every NIfTI header field with its code spelled out:
  - format, dimensions, units, datatype, scaling, cal range
  - sform and qform: code names, both matrices, quaternion and qfac, and how voxbox orients the image (with its
    obliquity)
  - `dim_info` (frequency, phase and slice axes), slice order and timing
  - intent, descrip and aux_file, and header extensions (readable ones previewed)
  - file sizes on disk and in memory
- **Sidecar (`J`).** Starts with the BIDS fields people check first, with units:
  - TR, TE, flip angle, field strength and scanner
  - phase-encoding direction, echo spacing and readout time
  - SliceTiming, summarised as count, range and distinct values

  After that, it lists every field: arrays are summarised and nested objects are indented.
- **Sidecar discovery.** voxbox reads `<name>.json` next to the image. In a BIDS dataset (one with
  `dataset_description.json` above the image) it also applies inherited sidecars, such as `task-rest_bold.json` at
  the root. More specific files override general ones, and each inherited key shows the file it came from.

## What it shows

- **Orientation.** The volume is shown in RAS+ space. It uses the sform if set, else the qform, else pixdim. The
  voxel axes are permuted and flipped to the nearest canonical axes, with no resampling.
  - Oblique acquisitions are flagged in the header with their tilt (e.g. `oblique 12°`).
  - Axial is seen from Superior (anterior up), coronal from Anterior, and sagittal from the Right (nose to the
    right).
  - The default is neurological convention: the subject's left is on screen left.
- **Aspect.** Voxel size (mm) is honoured, so anisotropic voxels look right. Images use the cell size the terminal
  reports. If half blocks look squashed with your font, adjust `--cell-aspect` (cell height / width, default 2).
- **Window.** The display range starts at the 2nd to 99.5th percentile of the first volume's non-zero voxels.
  Adjust it with `w`/`b` or a right-drag, and reset it with `r`. The header shows the colormap and the current
  window.
- **Downsampling.** When a slice is larger than its pane, each pixel averages the voxels it covers. That keeps a
  0.8 mm T1 from aliasing into speckle.
- **Status line.** Shows the voxel index (as stored in the file), world mm, and the value under the cursor
  (`scl_slope`/`scl_inter` applied).
- **Header line.** Shows the number of sidecar keys (`json 57`) when a sidecar was found.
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

- **Sidecar search.** Filter keys by name in the sidecar panel.
- **4D extras.** Cine playback and a time-series sparkline at the cursor.
- **More.** Overlays and label maps, `--snapshot` (print a static ortho view and exit), and published release binaries.

## Development

```sh
cargo test                                               # reader/orientation tests + insta frame snapshots
cargo clippy --all-targets
cargo run --release --example synth -- scratch           # phantom_t1, phantom_bold (4D) + phantom_bold.json
cargo run -- scratch/phantom_t1.nii.gz
FILE=scratch/phantom_bold.nii.gz KEYS="3 z Right" cargo run --example peek   # one frame as text
FILE=scratch/phantom_t1.nii.gz scripts/shot.sh /tmp/frame.png                # one frame as PNG (headless Chrome)
FILE=scratch/phantom_t1.nii.gz GRAPHICS=1 scripts/shot.sh /tmp/frame.png     # …with the image renderer
FILE=scratch/phantom_t1.nii.gz cargo run --release --example gfxbench         # ms per step / zoom-pan, per protocol
```

`GRAPHICS=1` emulates an iTerm2-capable terminal at 10×20 px cells: the frame shows exactly the pixels voxbox
would send.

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
