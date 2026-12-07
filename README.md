# <img src="docs/logo.svg" alt="" width="36" height="36"> voxbox

**A NIfTI viewer for the terminal.** Look at a brain image over ssh, on an HPC login node or inside a container,
without X11 forwarding or a desktop session.

[![release](https://img.shields.io/github/v/release/dheshanm/voxbox)](https://github.com/dheshanm/voxbox/releases/latest)
[![license](https://img.shields.io/badge/license-Unlicense-blue)](LICENSE)
![platform](https://img.shields.io/badge/platform-Linux%20%7C%20macOS-informational)

![voxbox: axial, coronal and sagittal panes through one cursor](docs/screenshot.png)

## What it does

- **Three orthogonal panes** (axial, coronal, sagittal) through one shared cursor, in RAS+ with correct voxel
  proportions and oblique scans flagged. Step through slices and through the volumes of a 4D series, or play through them.
- **Time series at the cursor** for 4D files: the voxel's signal across volumes, with mean, SD and tSNR; click the
  plot to jump to a volume. Diffusion files show their b-values (`.bval`) under it, by shell, and each image pane
  shows the current gradient direction (`.bvec`) as a compass on its edge.
- **Full resolution** in terminals with image support (kitty, Ghostty, WezTerm, iTerm2, foot, Konsole, VS Code);
  half-block characters everywhere else, including plain ssh and tmux.
- **Zoom** into any plane with an overview inset, down to individual voxels shown crisp for QC.
- **Lightbox** (`m`): evenly spaced slices of a plane side by side, as many as the screen holds, over the slices
  with data: a whole volume at a glance for QC. Also saved as one PNG per file with `--snapshot …:lightbox`.
- **Layers:** statistical maps, masks and segmentations over the image (`--overlay`, `--labels`), on any grid, with
  FreeSurfer / FSLeyes lookup tables, outlines, and the label name at the cursor; a layers panel (`L`) to show,
  hide, reorder and adjust them, with a window box under it for exact values and fine steps over a histogram.
- **Header and sidecar panels:** every NIfTI header field spelled out, and the BIDS JSON sidecar (with inherited
  sidecars) with the fields people check first: TR, TE, phase encoding, slice timing.
- **Many files at once** for QC: `n` / `p` step through them at the same world position; `o` opens a picker that
  filters the list, browses folders, or takes a new path or glob; mark several files with `Space` to open them
  together. Run `voxbox` with no arguments to browse for a file.
- **Scriptable:** `--dump --json` prints the header, orientation and statistics of every file as JSON Lines.
- **Snapshots:** save what a pane shows as a high-resolution PNG (`S`), or slices at the image's own resolution for a whole
  dataset at once (`--snapshot`), or draw one straight into the terminal.

Reads `.nii`, `.nii.gz` and `.hdr`/`.img` (NIfTI-1, NIfTI-2, Analyze), every common datatype, and FreeSurfer
`.mgz` / `.mgh`. A single binary, no
Python, FSL or other installs.

| Zoom | Header and sidecar | Half blocks (any terminal) |
|---|---|---|
| [![zoom view](docs/zoom.png)](docs/zoom.png) | [![metadata panel](docs/metadata.png)](docs/metadata.png) | [![half-block renderer](docs/halfblocks.png)](docs/halfblocks.png) |

## Install

Download the binary for your system from the [latest release](https://github.com/dheshanm/voxbox/releases/latest)
(static on Linux, so it runs on any cluster or container; no root needed):

```sh
case "$(uname -s)-$(uname -m)" in
  Linux-x86_64)  t=x86_64-unknown-linux-musl ;;
  Linux-aarch64) t=aarch64-unknown-linux-musl ;;
  Darwin-arm64)  t=aarch64-apple-darwin ;;
  Darwin-x86_64) t=x86_64-apple-darwin ;;
esac
mkdir -p ~/.local/bin
curl -fLo ~/.local/bin/voxbox "https://github.com/dheshanm/voxbox/releases/latest/download/voxbox-$t"
chmod +x ~/.local/bin/voxbox
```

Make sure `~/.local/bin` is on your `PATH`. To verify the download, compare it with the release's `SHA256SUMS`:

```sh
curl -fsSL https://github.com/dheshanm/voxbox/releases/latest/download/SHA256SUMS | grep "voxbox-$t\$"
shasum -a 256 ~/.local/bin/voxbox        # or sha256sum
```

The macOS binaries are not notarized: downloaded with `curl` they just run, but after a browser download run
`xattr -d com.apple.quarantine voxbox` first.

**Or build it** with Rust 1.90 or newer:

```sh
cargo install --git https://github.com/dheshanm/voxbox voxbox
```

For a cluster, you can also build the static Linux binary on any machine (macOS included, no Docker or extra linker)
and copy it over:

```sh
rustup target add x86_64-unknown-linux-musl
cargo build --release --target x86_64-unknown-linux-musl
scp target/x86_64-unknown-linux-musl/release/voxbox cluster:~/.local/bin/
```

Shell completions and a man page: `voxbox --completions bash|zsh|fish` and `voxbox --man` (see the
[guide](docs/GUIDE.md#shell-completions-and-man-page)).

### In a browser

The same viewer also builds as a static web page: drop files or a folder on it, and they are read in the browser tab
and never uploaded. Each release is deployed to <https://dheshanm.github.io/voxbox/>; see
[crates/voxbox-web/README.md](crates/voxbox-web/README.md) to build and host it yourself.

## Usage

```sh
voxbox                                      # no file: browse for one
voxbox sub-01_T1w.nii.gz                    # one image
voxbox sub-01_task-rest_bold.nii.gz         # 4D: ← → step through volumes, Space plays them
voxbox sub-*/anat/*T1w.nii.gz               # several files: n / p step through them, o picks one
voxbox ~/data/bids                          # every NIfTI under a directory
voxbox --at -42,-20,10 --cmap hot zstat.nii.gz   # start at a world position (mm), with a colour map
voxbox T1w.nii.gz --overlay zstat1.nii.gz:lo=3.1  # a thresholded statistical map over the anatomy
voxbox T1w.nii.gz --labels aparc+aseg.mgz:outline # segmentation outlines (names with lut= or $FREESURFER_HOME)
voxbox --dump --json bids/ | jq .orientation     # header and orientation as JSON Lines, no viewer
voxbox --snapshot 'qc/{stem}.png:plane=sagittal' sub-*/anat/*T1w.nii.gz   # a PNG of each, no viewer
voxbox --snapshot 'qc/{stem}_lb.png:plane=axial,lightbox' sub-*/anat/*T1w.nii.gz  # a lightbox PNG of each
voxbox --detect                             # version, terminal support, and how to get full resolution
```

| Key | | Key | |
|---|---|---|---|
| `↑` `↓` | slice | `Tab` `1` `2` `3` | switch pane |
| `←` `→` | volume (4D; of the selected layer) | `z` `+` `-` | zoom |
| `n` `p` `o` | next / previous / pick or browse file | `c` | colour map |
| `i` / `J` | header / sidecar panel | `w` `b` `r` | contrast, brightness, reset |
| `R` | radiological ↔ neurological | `s` | crisp ↔ smooth voxels |
| `t` | time-series plot (4D) | `?` `q` | all keys, quit |
| `L` | layers panel | `v` `V` | show / hide layer, all layers |
| `:` | go to voxel: type `i j k` (and `t` for 4D) | `'` | jump: press labels on a grid to place the cursor |
| `S` | save the slice as PNG | `h` `j` `k` `l` | move the cursor (left, down, up, right) |
| `F10` | menus (File, View, Display, …) | `a` | add a layer |
| `m` | lightbox: many slices at once | `Space` `<` `>` | play / pause volumes (4D), speed and direction |
| `#` `P` | crosshair, plane colours (on: lines match panes) | `Esc` | close a panel or view (never quits) |

New to the terminal? The menubar on the top row (File, View, Display, Navigate, Panels, Help) works like a desktop
app's: click a title, pick an item. Every item shows its key, so the menus also teach the shortcuts (`F10` opens them
from the keyboard; `--no-menu` hides the bar).

The mouse works too: click to move the cursor, scroll to step slices, right-drag to adjust the window (or click it in
the header for the window box), double-click a pane to zoom. Every key hint in the footer, the layers panel and the file picker is a button, and the picker browses
with clicks and double-clicks, so voxbox can be used without the keyboard. Start-up
options: `--at X,Y,Z` (mm) or `--at vox:I,J,K` (slices), `--vol N`, `--window LO,HI`, `--cmap`, `--overlay`, `--labels`, `--smooth`, `--radiological`, `--snapshot`, `--graphics`, `--no-mouse`, `--no-menu`, `--jump-timeout MS`, `--fps N`
(`voxbox --help` for all).

**[User guide →](docs/GUIDE.md)** every key, the zoom view, the metadata panels, how orientation and windowing work,
terminal setup (VS Code needs two settings for images) and scripting recipes.

## Compared with

| Tool | What it does |
|---|---|
| FSLeyes, ITK-SNAP, MRtrix `mrview`, Freeview | full GUI viewers; over ssh they need X11 forwarding or a remote desktop |
| `fslhd`, `nib-ls`, `mrinfo` | header as text, no image |
| `fslstats`, nibabel scripts | numbers, not a look at the image |
| [mrpeek](https://github.com/MRtrix3/mrpeek) (MRtrix3), [niicat](https://github.com/MIC-DKFZ/niicat) | images in the terminal through sixel; mrpeek also steps through 4D and plots it |
| [pydcmview](https://github.com/apleynes/pydcmview) | 2D slices of DICOM, NRRD and NIfTI in the terminal (sixel, kitty or blocks), with windowing; a Python install |
| [headjack](https://github.com/childmindresearch/headjack) | one slice at a time in terminal characters, with a metadata view |
| [ascnii](https://pypi.org/project/ascnii/) | slices as ASCII art |

voxbox is for the quick look in between: the image, header and sidecar, in the terminal you already have open. Among
the terminal viewers it adds three orthogonal panes through one cursor, overlays and segmentations, BIDS sidecars and
diffusion gradients, many files at once for QC, batch snapshots and JSON output, and full resolution where the terminal
allows it with half blocks everywhere else.

## Contributing

Issues and pull requests are welcome. Files that load wrongly are especially useful; a `voxbox --dump` of one is
usually enough to reproduce the bug, without sharing the image.

```sh
cargo test                                          # reader/orientation tests + frame snapshots
cargo run --release --example synth -- scratch      # phantom volumes to try voxbox without data
cargo run -- scratch/phantom_t1.nii.gz
```

See [CONTRIBUTING.md](CONTRIBUTING.md) for testing against your own data, the code layout, and how releases are made.

## License

[Unlicense](LICENSE) (public domain).
