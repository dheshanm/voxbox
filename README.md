# <img src="https://raw.githubusercontent.com/dheshanm/voxbox/master/docs/logo.svg" alt="" width="36" height="36"> voxbox

**A neuroimaging viewer for the terminal.** voxbox displays NIfTI, MGH, NRRD, MRtrix and DICOM data over ssh, on HPC
login nodes and inside containers, without X11 forwarding, a desktop session or a Python environment.

[![release](https://img.shields.io/github/v/release/dheshanm/voxbox)](https://github.com/dheshanm/voxbox/releases/latest)
[![crates.io](https://img.shields.io/crates/v/voxbox)](https://crates.io/crates/voxbox)
[![license](https://img.shields.io/badge/license-Unlicense-blue)](https://github.com/dheshanm/voxbox/blob/master/LICENSE)
![platform](https://img.shields.io/badge/platform-Linux%20%7C%20macOS-informational)
[![web](https://img.shields.io/badge/try_it-in_your_browser-8a63d2)](https://dheshanm.github.io/voxbox/)

![voxbox on a real subject: a T1w with its FreeSurfer segmentation, a BOLD run's time series, diffusion gradients, and the BIDS sidecar](https://raw.githubusercontent.com/dheshanm/voxbox/master/docs/demo.gif)

voxbox is intended for the rapid visual inspection of images on remote systems: for example, verifying a
registration, checking a brain mask, or identifying motion artefacts in a BOLD series. Data need not be transferred,
and no graphical session is required. voxbox is distributed as a single statically linked executable. In terminals
that support inline graphics (kitty, Ghostty, WezTerm, iTerm2, foot, Konsole, VS Code), images are rendered at full
resolution; in all other terminals, including tmux, they are rendered with Unicode half-block characters.

## Quick start

```sh
# Linux or macOS: install to ~/.local/bin (administrator rights are not required)
case "$(uname -s)-$(uname -m)" in
  Linux-x86_64)  t=x86_64-unknown-linux-musl ;;
  Linux-aarch64) t=aarch64-unknown-linux-musl ;;
  Darwin-arm64)  t=aarch64-apple-darwin ;;
  Darwin-x86_64) t=x86_64-apple-darwin ;;
esac
mkdir -p ~/.local/bin
curl -fLo ~/.local/bin/voxbox "https://github.com/dheshanm/voxbox/releases/latest/download/voxbox-$t"
chmod +x ~/.local/bin/voxbox

voxbox sub-01_T1w.nii.gz
```

Pressing `?` lists all key bindings; the same functions are available from the menus on the top row. A
**[browser version](https://dheshanm.github.io/voxbox/)** requires no installation; files opened in it are read
locally and are never uploaded.

## Features

- **Orthogonal views**: axial, coronal and sagittal panes linked by a shared cursor, with zoom and a lightbox mode.
- **Overlays and segmentations**: statistical maps, masks and FreeSurfer label maps, aligned by world coordinates
  even when their voxel grid differs from that of the underlying image.
- **4D and diffusion data**: the time series at the cursor (with mean, SD and tSNR), playback through volumes,
  b-value shells and gradient directions.
- **Metadata**: every header field (NIfTI and MGH; a NRRD's fields; an MRtrix image's keys; a DICOM series' main
  attributes, never patient identifiers), and the BIDS JSON sidecar, including sidecars inherited through the dataset
  hierarchy.
- **Quality control across files**: navigation between files at a fixed world position, and an integrated file
  picker.
- **Scripting**: batch PNG snapshots and JSON output of header information.
- **Shareable views**: links that reproduce the file, cursor position and layers in the web viewer.

Supported formats: `.nii`, `.nii.gz` and `.hdr`/`.img` (NIfTI-1, NIfTI-2, Analyze), FreeSurfer `.mgz`/`.mgh`,
NRRD `.nrrd`/`.nhdr` (raw, gzip or ASCII data, attached or in a file of its own; a DWI's `DWMRI_*` gradients are read),
MRtrix `.mif`/`.mif.gz`/`.mih` (any layout and datatype, `Bit` masks included; a `dw_scheme` is read), and DICOM
series (classic slices with or without a file extension, Siemens mosaics and enhanced multi-frame files; echoes and
time points become volumes, and diffusion b-values and directions are read). DICOM may be stored uncompressed,
deflated, or compressed with JPEG (baseline, extended, lossless), RLE or JPEG 2000 (in the terminal app); JPEG-LS is
not read. Opening any file of a DICOM series opens the whole series; a folder lists one entry per series.

| Layers: segmentation on the T1w | Time series (BOLD) | Diffusion: shells and directions |
|---|---|---|
| [![aparc+aseg outlines over a T1w, label name at the cursor](https://raw.githubusercontent.com/dheshanm/voxbox/master/docs/screenshot.png)](https://github.com/dheshanm/voxbox/blob/master/docs/screenshot.png) | [![a BOLD run with the time series at the cursor](https://raw.githubusercontent.com/dheshanm/voxbox/master/docs/timeseries.png)](https://github.com/dheshanm/voxbox/blob/master/docs/timeseries.png) | [![a DWI volume with b-values and gradient compass](https://raw.githubusercontent.com/dheshanm/voxbox/master/docs/diffusion.png)](https://github.com/dheshanm/voxbox/blob/master/docs/diffusion.png) |
| **Zoom** | **Lightbox** | **BIDS sidecar, with inheritance** |
| [![zoomed coronal view with an overview inset](https://raw.githubusercontent.com/dheshanm/voxbox/master/docs/zoom.png)](https://github.com/dheshanm/voxbox/blob/master/docs/zoom.png) | [![lightbox of axial slices](https://raw.githubusercontent.com/dheshanm/voxbox/master/docs/lightbox.png)](https://github.com/dheshanm/voxbox/blob/master/docs/lightbox.png) | [![the sidecar panel: key fields and their sources](https://raw.githubusercontent.com/dheshanm/voxbox/master/docs/metadata.png)](https://github.com/dheshanm/voxbox/blob/master/docs/metadata.png) |

Where terminal graphics are unavailable (e.g. plain ssh or tmux), the same view is rendered in
[half blocks](https://github.com/dheshanm/voxbox/blob/master/docs/halfblocks.png).

## Usage examples

```sh
voxbox                                            # no file given: open the file browser
voxbox sub-01_task-rest_bold.nii.gz               # 4D image: ← → step through volumes, Space plays
voxbox sub-*/anat/*T1w.nii.gz                     # several files: n / p step between them
voxbox T1w.nii.gz --overlay zstat1.nii.gz:lo=3.1  # thresholded statistical map over the anatomy
voxbox T1w.nii.gz --labels aparc+aseg.mgz:outline # segmentation outlines with label names
voxbox --at -42,-20,10 --cmap hot zstat.nii.gz    # initial world position (mm) and colour map
voxbox --snapshot 'qc/{stem}.png:plane=sagittal' sub-*/anat/*T1w.nii.gz   # one QC image per file
voxbox --dump --json bids/ | jq .orientation      # header and orientation as JSON Lines
```

`voxbox --help` lists all options; `voxbox --detect` reports how the current terminal will render images.

## Principal key bindings

| Key | Does |
|---|---|
| `↑` `↓` or scroll | change slice |
| `←` `→`, `Space` | change volume, play (4D) |
| `Tab` `1` `2` `3`, or click | switch pane, move the cursor |
| `z` `+` `-` | zoom |
| `w` `b` `r`, or right-drag | contrast, brightness, reset |
| `c` | colour map |
| `L` | layers panel |
| `i` `J` | header, BIDS sidecar |
| `n` `p` `o` | next, previous, open a file |
| `?` `q` | all keys, quit |

The complete list of key bindings and mouse actions is given in the
[user guide](https://github.com/dheshanm/voxbox/blob/master/docs/GUIDE.md#keys-and-mouse).

## Web viewer and server

**Web viewer.** The same viewer is available as a static web page at <https://dheshanm.github.io/voxbox/>. Files are
read within the browser tab and are never uploaded. Instructions for self-hosting are given in
[crates/voxbox-web](https://github.com/dheshanm/voxbox/blob/master/crates/voxbox-web/README.md).

**Server deployment.** `voxbox-server` serves the web viewer alongside a data store, so that a link such as
`https://voxbox.lab.org/?open=/data/bids/sub-01/anat/sub-01_T1w.nii.gz&at=vox:90,108,90` opens a file directly from
the server's disk. The server provides read-only access and no authentication of its own; it should therefore be
deployed behind an authenticating proxy (e.g. Authentik or oauth2-proxy). See
[crates/voxbox-server](https://github.com/dheshanm/voxbox/blob/master/crates/voxbox-server/README.md).

<details>
<summary><b>More ways to install</b></summary>

**Verify the download** against the release's `SHA256SUMS`:

```sh
curl -fsSL https://github.com/dheshanm/voxbox/releases/latest/download/SHA256SUMS | grep "voxbox-$t\$"
shasum -a 256 ~/.local/bin/voxbox        # or sha256sum
```

**macOS:** the binaries are not notarized. Binaries downloaded with `curl` run directly; after a download through a
web browser, the quarantine attribute must first be removed with `xattr -d com.apple.quarantine voxbox`.

**With cargo** (Rust 1.90 or newer):

```sh
cargo install --locked voxbox                                            # from crates.io
cargo binstall voxbox                                                    # the release binary, no build
cargo install --locked --git https://github.com/dheshanm/voxbox voxbox   # latest commit
```

**A static Linux binary for a cluster** can be cross-compiled on any host, including macOS, without Docker:

```sh
rustup target add x86_64-unknown-linux-musl
cargo build --release --target x86_64-unknown-linux-musl
scp target/x86_64-unknown-linux-musl/release/voxbox cluster:~/.local/bin/
```

**Shell completions and a man page:** `voxbox --completions bash|zsh|fish` and `voxbox --man` (see the
[guide](https://github.com/dheshanm/voxbox/blob/master/docs/GUIDE.md#shell-completions-and-man-page)).

</details>

<details>
<summary><b>How it compares with other tools</b></summary>

voxbox occupies the space between full graphical viewers and header-inspection utilities. Relative to existing
terminal viewers, it additionally provides three linked orthogonal panes, overlays and segmentations, BIDS sidecars,
diffusion gradients, multi-file quality control, batch snapshots and JSON output.

| Tool | What it does |
|---|---|
| FSLeyes, ITK-SNAP, MRtrix `mrview`, Freeview | full GUI viewers; over ssh they need X11 forwarding or a remote desktop |
| `fslhd`, `nib-ls`, `mrinfo` | header as text, no image |
| `fslstats`, nibabel scripts | numbers, not a look at the image |
| [mrpeek](https://github.com/MRtrix3/mrpeek) (MRtrix3), [niicat](https://github.com/MIC-DKFZ/niicat) | images in the terminal through sixel; mrpeek also steps through 4D and plots it |
| [pydcmview](https://github.com/apleynes/pydcmview) | 2D slices of DICOM, NRRD and NIfTI in the terminal (sixel, kitty or blocks), with windowing; a Python install |
| [headjack](https://github.com/childmindresearch/headjack) | one slice at a time in terminal characters, with a metadata view |
| [ascnii](https://pypi.org/project/ascnii/) | slices as ASCII art |

</details>

## Learn more

The **[user guide](https://github.com/dheshanm/voxbox/blob/master/docs/GUIDE.md)** documents all key bindings and
mouse actions, the zoom and lightbox views, layers, the handling of orientation and intensity windowing, terminal
configuration (including the two settings VS Code requires to display images), snapshots and scripting.

## Contributing

Issues and pull requests are welcome. Reports of files that load incorrectly are particularly valuable; the output
of `voxbox --dump` is usually sufficient to reproduce a problem without sharing the image itself.

```sh
cargo test                                          # reader and orientation tests, frame snapshots
cargo run --release --example synth -- scratch      # synthetic phantom volumes, for testing without data
cargo run -- scratch/phantom_t1.nii.gz
```

[CONTRIBUTING.md](https://github.com/dheshanm/voxbox/blob/master/CONTRIBUTING.md) describes testing against local
data, the layout of the code and the release process.

## Data

The images on this page are of one subject of **AOMIC-PIOP1** ([OpenNeuro ds002785](https://openneuro.org/datasets/ds002785),
CC0): Snoek, L., van der Miesen, M.M., Beemsterboer, T., van der Leij, A., Eigenhuis, A., & Scholte, H.S. (2021).
The Amsterdam Open MRI Collection, a set of multimodal MRI datasets for individual difference analyses.
*Scientific Data* 8, 85. [doi:10.1038/s41597-021-00870-6](https://doi.org/10.1038/s41597-021-00870-6). The T1w is
defaced, as published. To make them again: `scripts/demo-data.sh && scripts/demo.sh`.

## License

[Unlicense](https://github.com/dheshanm/voxbox/blob/master/LICENSE) (public domain).
