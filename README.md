# <img src="https://raw.githubusercontent.com/dheshanm/voxbox/master/docs/logo.svg" alt="" width="36" height="36"> voxbox

**A NIfTI viewer for the terminal.** Look at a brain image over ssh, on an HPC login node or inside a container,
without X11 forwarding or a desktop session.

[![release](https://img.shields.io/github/v/release/dheshanm/voxbox)](https://github.com/dheshanm/voxbox/releases/latest)
[![crates.io](https://img.shields.io/crates/v/voxbox)](https://crates.io/crates/voxbox)
[![license](https://img.shields.io/badge/license-Unlicense-blue)](https://github.com/dheshanm/voxbox/blob/master/LICENSE)
![platform](https://img.shields.io/badge/platform-Linux%20%7C%20macOS-informational)
[![web](https://img.shields.io/badge/try_it-in_your_browser-8a63d2)](https://dheshanm.github.io/voxbox/)

![voxbox on a real subject: a T1w with its FreeSurfer segmentation, a BOLD run's time series, diffusion gradients, and the BIDS sidecar](https://raw.githubusercontent.com/dheshanm/voxbox/master/docs/demo.gif)

One static binary: no Python, FSL or X server. Images are drawn at full resolution in terminals that support
graphics (kitty, Ghostty, WezTerm, iTerm2, foot, Konsole, VS Code), and in half-block characters everywhere else,
including plain ssh and tmux. **[Try it in your browser](https://dheshanm.github.io/voxbox/)**: the same viewer as a
web page, where files you drop are read in the tab and never uploaded.

## What it does

**Look**
- **Three orthogonal panes** (axial, coronal, sagittal) through one shared cursor, in RAS+ with correct voxel
  proportions. Oblique scans are flagged.
- **Zoom** into any plane down to individual voxels, with an overview inset.
- **Lightbox** (`m`): evenly spaced slices of a plane side by side, covering the slices with data, for a whole
  volume at a glance.

**Layers**
- Statistical maps, masks and segmentations over the image (`--overlay`, `--labels`), **on any grid**: a FreeSurfer
  `aparc+aseg.mgz` sits on the native T1w by world coordinates.
- FreeSurfer / FSLeyes lookup tables, outlines, and the label name at the cursor.
- A layers panel (`L`) to show, hide, reorder and adjust layers, with a window box and histogram for exact values.
- **Layer thumbnails** (`u`, or `--strip`; off by default): where the screen has room, a strip beside the blended
  panes shows each image on its own, in every plane, even the hidden ones.

**4D and diffusion**
- **Time series at the cursor**: the voxel's signal across volumes, with mean, SD and tSNR. Click the plot to jump
  to a volume; `Space` plays through them. With a 4D layer selected, the plot (and the diffusion display below)
  shows that layer, so you can switch between two DWI runs.
- **Diffusion:** b-values (`.bval`) by shell under the plot, and the gradient direction (`.bvec`) of each volume as a
  compass on each pane's edge.

**Metadata**
- Every NIfTI header field, spelled out (`i`).
- The BIDS JSON sidecar (`J`), including sidecars inherited from higher in the dataset, with the fields people check
  first: TR, TE, phase encoding, slice timing.

**Many files, for QC**
- `n` / `p` step through files at the same world position. `o` opens a picker that filters, browses folders, or
  takes a path or glob, and `Space` marks several files to open together.
- `voxbox` with no arguments browses for a file.

**Sharing**
- **Links to a view**: `Y` copies a link that opens the file, its layers, the cursor, volume and colour map in the
  web viewer, for a chat or a QC report (in the terminal without a server, the `voxbox …` command that does). [voxbox-server](https://github.com/dheshanm/voxbox/blob/master/crates/voxbox-server/README.md) serves the viewer next to
  your data behind your sign-in proxy, so links open files on the server's disk; files at `https://` URLs work too.

**Scripting**
- `--dump --json` prints the header, orientation and statistics of every file as JSON Lines.
- `--snapshot` saves PNGs of slices or lightboxes at the image's own resolution, for a whole dataset at once.
- `S` saves what a pane shows.

Reads `.nii`, `.nii.gz` and `.hdr`/`.img` (NIfTI-1, NIfTI-2, Analyze) in every common datatype, and FreeSurfer
`.mgz` / `.mgh`.

| Layers: segmentation on the T1w | Time series (BOLD) | Diffusion: shells and directions |
|---|---|---|
| [![aparc+aseg outlines over a T1w, label name at the cursor](https://raw.githubusercontent.com/dheshanm/voxbox/master/docs/screenshot.png)](https://github.com/dheshanm/voxbox/blob/master/docs/screenshot.png) | [![a BOLD run with the time series at the cursor](https://raw.githubusercontent.com/dheshanm/voxbox/master/docs/timeseries.png)](https://github.com/dheshanm/voxbox/blob/master/docs/timeseries.png) | [![a DWI volume with b-values and gradient compass](https://raw.githubusercontent.com/dheshanm/voxbox/master/docs/diffusion.png)](https://github.com/dheshanm/voxbox/blob/master/docs/diffusion.png) |
| **Zoom** | **Lightbox** | **BIDS sidecar, with inheritance** |
| [![zoomed coronal view with an overview inset](https://raw.githubusercontent.com/dheshanm/voxbox/master/docs/zoom.png)](https://github.com/dheshanm/voxbox/blob/master/docs/zoom.png) | [![lightbox of axial slices](https://raw.githubusercontent.com/dheshanm/voxbox/master/docs/lightbox.png)](https://github.com/dheshanm/voxbox/blob/master/docs/lightbox.png) | [![the sidecar panel: key fields and their sources](https://raw.githubusercontent.com/dheshanm/voxbox/master/docs/metadata.png)](https://github.com/dheshanm/voxbox/blob/master/docs/metadata.png) |

Without terminal graphics, for example over plain ssh or in tmux, the same view is drawn in
[half blocks](https://github.com/dheshanm/voxbox/blob/master/docs/halfblocks.png).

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

Make sure `~/.local/bin` is on your `PATH`. The macOS binaries are not notarized: downloaded with `curl` they just
run, but after a browser download run `xattr -d com.apple.quarantine voxbox` first.

<details>
<summary>Verify the download</summary>

Compare it with the release's `SHA256SUMS`:

```sh
curl -fsSL https://github.com/dheshanm/voxbox/releases/latest/download/SHA256SUMS | grep "voxbox-$t\$"
shasum -a 256 ~/.local/bin/voxbox        # or sha256sum
```

</details>

<details>
<summary>With cargo, or from source</summary>

With Rust 1.90 or newer, from [crates.io](https://crates.io/crates/voxbox):

```sh
cargo install --locked voxbox
```

or, with [cargo-binstall](https://github.com/cargo-bins/cargo-binstall), the release's binary without building it:
`cargo binstall voxbox`. For the latest commit, unreleased:
`cargo install --locked --git https://github.com/dheshanm/voxbox voxbox`.

For a cluster, you can also build the static Linux binary on any machine (macOS included, no Docker or extra linker)
and copy it over:

```sh
rustup target add x86_64-unknown-linux-musl
cargo build --release --target x86_64-unknown-linux-musl
scp target/x86_64-unknown-linux-musl/release/voxbox cluster:~/.local/bin/
```

</details>

Shell completions and a man page: `voxbox --completions bash|zsh|fish` and `voxbox --man` (see the
[guide](https://github.com/dheshanm/voxbox/blob/master/docs/GUIDE.md#shell-completions-and-man-page)).

### In a browser

The same viewer also builds as a static web page: drop files or a folder on it, and they are read in the browser tab
and never uploaded. Each release is deployed to <https://dheshanm.github.io/voxbox/>; see
[crates/voxbox-web/README.md](https://github.com/dheshanm/voxbox/blob/master/crates/voxbox-web/README.md) to build and host it yourself.

### On a server, for links

`voxbox-server` (static Linux binaries in the release; from source, `scripts/build-server.sh`) serves the web viewer
next to your data, so that links open files on the server's disk:
`https://voxbox.lab.org/?open=/data/bids/sub-01/anat/sub-01_T1w.nii.gz&at=vox:90,108,90`. It only reads and has no
sign-in of its own: run it behind your sign-in proxy (Authentik, oauth2-proxy). See
[crates/voxbox-server/README.md](https://github.com/dheshanm/voxbox/blob/master/crates/voxbox-server/README.md).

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
VOXBOX_SHARE_URL=https://voxbox.lab.org voxbox --link --at 0,-20,10 T1w.nii.gz  # a link to it in the web viewer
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
| `Y` | copy a link to this view (or the command that opens it) | | |
| `F10` | menus (File, View, Display, …) | `a` | add a layer |
| `m` | lightbox: many slices at once | `Space` `<` `>` | play / pause volumes (4D), speed and direction |
| `#` `P` | crosshair, plane colours (on: lines match panes) | `Esc` | close a panel or view (never quits) |

New to the terminal? The menubar on the top row (File, View, Display, Navigate, Panels, Help) works like a desktop
app's: click a title, pick an item. Every item shows its key, so the menus also teach the shortcuts (`F10` opens them
from the keyboard; `--no-menu` hides the bar).

The mouse works too: click to move the cursor, scroll to step slices, right-drag to adjust the window (or click it in
the header for the window box), double-click a pane to zoom, drag a row of the layers panel to move it through the stack. Every key hint in the footer, the layers panel and the file picker is a button, and the picker browses
with clicks and double-clicks, so voxbox can be used without the keyboard. Start-up
options: `--at X,Y,Z` (mm) or `--at vox:I,J,K` (slices), `--vol N`, `--window LO,HI`, `--cmap`, `--overlay`, `--labels`, `--smooth`, `--radiological`, `--snapshot`, `--graphics`, `--no-mouse`, `--no-menu`, `--strip`, `--jump-timeout MS`, `--fps N`
(`voxbox --help` for all).

**[User guide →](https://github.com/dheshanm/voxbox/blob/master/docs/GUIDE.md)** every key, the zoom view, the metadata panels, how orientation and windowing work,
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

See [CONTRIBUTING.md](https://github.com/dheshanm/voxbox/blob/master/CONTRIBUTING.md) for testing against your own data, the code layout, and how releases are made.

## Data

The images on this page are of one subject of **AOMIC-PIOP1** ([OpenNeuro ds002785](https://openneuro.org/datasets/ds002785),
CC0): Snoek, L., van der Miesen, M.M., Beemsterboer, T., van der Leij, A., Eigenhuis, A., & Scholte, H.S. (2021).
The Amsterdam Open MRI Collection, a set of multimodal MRI datasets for individual difference analyses.
*Scientific Data* 8, 85. [doi:10.1038/s41597-021-00870-6](https://doi.org/10.1038/s41597-021-00870-6). The T1w is
defaced, as published. To make them again: `scripts/demo-data.sh && scripts/demo.sh`.

## License

[Unlicense](https://github.com/dheshanm/voxbox/blob/master/LICENSE) (public domain).
