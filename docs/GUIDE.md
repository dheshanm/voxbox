# voxbox guide

Everything the [README](../README.md) leaves out: every key, how the image is drawn and oriented, the metadata
panels, working through many files, and scripting.

- [Opening files](#opening-files)
- [Keys and mouse](#keys-and-mouse)
- [Zoom](#zoom)
- [Lightbox](#lightbox)
- [Metadata panels](#metadata-panels)
- [Layers: overlays and label maps](#layers-overlays-and-label-maps)
- [How the image is shown](#how-the-image-is-shown)
- [Terminals and image quality](#terminals-and-image-quality)
- [Snapshots](#snapshots)
- [Scripting with `--dump --json`](#scripting-with---dump---json)
- [Shell completions and man page](#shell-completions-and-man-page)
- [Roadmap](#roadmap)

## Opening files

```sh
voxbox                                  # no file: the welcome screen (o opens the file browser)
voxbox sub-01_T1w.nii.gz                 # one image
voxbox sub-*/anat/*T1w.nii.gz            # several: the shell expands the glob
voxbox 'derivatives/**/*_mask.nii.gz'    # quoted: voxbox expands it, ** included
voxbox ~/data/bids                       # a directory: every image below it (one entry per DICOM series)
voxbox dwi.nhdr                          # a NRRD header (its data file is found beside it)
voxbox fod.mif.gz                        # an MRtrix image (a .mih header finds its data file the same way)
voxbox /scans/T1_MPRAGE/IM0001           # any file of a DICOM series opens the whole series
```

- `n` / `p` open the next / previous file. The cursor stays at the same world position (mm) and the same volume
  index, so you compare the same spot in every file. The header shows which file this is (`[3/12]`).
- `o` opens the file picker. With several files it lists them: type to filter (every word must appear in the path,
  case ignored), `↑↓` to choose, `Enter` to open. `Tab` switches to the **file browser** (where `o` starts with a
  single file, or none):
  - it shows one folder at a time — its subfolders and images — read in the background, so a slow network disk
    doesn't freeze the viewer. It opens in the folder you last chose a file from, else the current file's;
  - type to filter the folder (start with `.` to see hidden entries); `→` or `Enter` goes into a folder, `←` (or
    `Backspace` with nothing typed) goes up; `→` or `Enter` on an image opens it, adding it to the end of the file list if
    it isn't there yet, so `n` / `p` still step through everything;
  - type a path (`../sub-02`, `~/data`, `/scratch/run1.nii.gz`) and `Enter` goes to that folder or opens that file;
    relative paths are taken from the folder shown;
  - a glob (`**/*bold.nii.gz`) + `Enter`, or `Ctrl-O` on a folder (all images below it), replaces the file list with
    what it finds;
  - `Space` marks an image (or unmarks it) and moves down, here or in any other folder you go to, or in the files
    list; `Enter` then opens every marked image at once, adding those not yet there to the end of the file list and
    showing the first. While a filter is typed, `Space` types a space (filter words are separated by spaces):
    `Ctrl-Space` marks then;
  - a folder's DICOM files are one row per series, in series-number order: `#2 AAHScout · 1 file`. `Enter` opens
    the series, and a typed filter matches the series' description as well as its file names (`dmri` finds the
    diffusion series). The series are found from the start of each file's header, on several threads, when the folder
    is listed, and remembered while it doesn't change. In the browser, voxbox-server sends them with its listing; in a
    folder dropped on the page, where nothing can tell, every DICOM file is a row of its own;
  - with the mouse: click a row to select it, double-click to go into a folder or open a file, click a folder name
    in the title to jump back up to it, and click the keys along the bottom (`← up`, `Tab`, `Esc close`, …).
- Directories are searched recursively, skipping hidden entries, up to 20,000 files. `.img` files are only opened
  when named directly (their `.hdr` is what gets listed). A folder's DICOM files give one entry per series (its first
  file by name), and DICOM files without an extension are recognised by their content.
- Only one file is in memory at a time, so stepping through large 4D series is fine; each one loads in the
  background, with a progress bar, as you get to it.

### Start-up options

Open the viewer where you want to look, instead of stepping there:

| Option | Effect |
|---|---|
| `--at X,Y,Z` | cursor at this world position in mm (the sform/qform space). Outside the image, the nearest voxel. |
| `--at vox:I,J,K` | cursor at these voxel (slice) indices, as stored in the file and counting from 0 — the status bar's `vox`. Past the end of an axis, its last slice. |
| `--vol N` | start at volume `N` of a 4D series, counting from 0 like the header (`vol 12 of 0–39`); clamped to the last |
| `--window LO,HI` | display window in scaled values instead of the automatic range (`r` still resets to automatic) |
| `--cmap MAP` | `gray` (default), `hot`, `inferno`, `viridis` or `cool-warm` |
| `--overlay FILE[:OPTS]` | draw a statistical map, mask or probability map over the image (repeatable; see [Layers](#layers-overlays-and-label-maps)) |
| `--labels FILE[:OPTS]` | draw a segmentation, parcellation or atlas over the image, coloured and named by a lookup table (repeatable) |
| `--smooth` | bilinear interpolation instead of crisp voxels (`s` while running) |
| `--radiological` | radiological convention: the patient's right on the screen's left (`R` while running; also the default for `--snapshot`) |
| `--graphics MODE` | `auto` (default), `kitty`, `sixel`, `iterm2` or `off` (half blocks) |
| `--color MODE` | `auto` (default), `truecolor` or `256`, for half blocks |
| `--cell-aspect R` | font cell height / width for half blocks (default 2) |
| `--no-mouse` | keep the terminal's own text selection |
| `--strip` | start with the [layer thumbnails](#layer-thumbnails) on (`u` while running) |
| `--jump-timeout MS` | how long jump mode (`'`) waits for the next label after a pick (default 5000) |
| `--fps N` | volumes per second when playing through a 4D image with `Space` (default 5; 0.1 to 60, negative to play backward) |
| `--log PATH` | append a debug log (filter with `RUST_LOG`) |

### Formats

`.nii` and `.hdr`/`.img` pairs (NIfTI-1, NIfTI-2, Analyze 7.5), either endianness, any of them gzipped, and
FreeSurfer's `.mgz` / `.mgh` (uint8, int16, int32 and float32; the vox2ras becomes the sform). All the usual NIfTI
datatypes: integers from 8 to 64 bits, `float32` and `float64`, complex (shown as magnitude) and RGB (shown as
luminance). Dimensions 5–7 are flattened into the volume axis. Voxels stay in their stored type, so a 4D series takes
its on-disk (uncompressed) size in memory.

**NRRD**: a `.nrrd`, or a `.nhdr` whose data is in a file of its own (named by `data file:`, beside it). Raw, gzip
or ASCII data, any integer or float type, either endianness; `byte skip: -1` takes the data from the end of the
(decompressed) file, as a `.nhdr` written over a `.nii.gz` does. The axes with `space directions` are x, y and z; any
other axis (a DWI's `list`, wherever it comes) becomes the volume axis. `space directions` and `space origin` give the
sform, turned into RAS from the header's `space` (LPS, LAS, RAS). A DWI's `DWMRI_b-value` and `DWMRI_gradient_NNNN`
give its gradient table.

**MRtrix**: a `.mif` (or `.mif.gz`), or a `.mih` whose data is in the file(s) its `file:` lines name, beside it. Every
`layout` is read: axes stored in another order are reordered, and an axis stored backwards (`-0`) is turned around in
the transform rather than in memory. Datatypes `Bit` (shown as 0 / 1), 8- to 64-bit integers, 32- and 64-bit floats and
complex (shown as magnitude), either byte order; `scaling` is applied. `transform` and `vox` give the sform (scanner
space, RAS). A `dw_scheme` gives the gradient table, its directions turned into the voxel frame. The header panel lists
every key, but counts the `dw_scheme` rows, and doesn't show `comments`: MRtrix copies a DICOM's patient name and birth
date into them.

**DICOM**: opening any file of a series opens all of it, from the files beside it with the same Series Instance UID
and image orientation. Classic images (one per file, with `.dcm`, `.IMA` or no extension), Siemens mosaics (a volume's
slices as tiles in one file) and enhanced multi-frame files (many frames in one file) all work. Slices are sorted along
the slice normal; images at the same position (echoes, time points, diffusion directions) become volumes, in echo
then time order. A multi-frame file without per-frame positions (a cine) gives its frames as volumes. The sform comes
from the image position and orientation (LPS, turned into RAS); a rescale that differs between images makes the
values float32. The pixel data may be stored as is (implicit or explicit VR, either byte order, or the whole file
deflated) or compressed: JPEG baseline, extended (8-bit) and lossless, RLE, and JPEG 2000 (also high-throughput) are
decoded, a series' files on several threads. JPEG 2000 is read in the terminal app only (its decoder doesn't build for
the browser). JPEG-LS and 12-bit JPEG Extended are refused, with their transfer syntax named, since their only
decoders are C or C++ libraries that voxbox's single static binary leaves out: convert such a series with
`gdcmconv --raw` or dcm2niix. A series compressed with a loss (a lossy transfer syntax, or Lossy Image Compression
`01`) says so: `lossy` in amber after the datatype in the header line, and a `Lossy` field in the header panel, since
its values are not exactly the scanner's. A `DICOMDIR` is refused with a note to open one of the images it lists. A series in several orientations (a 3-plane localizer) opens in the orientation of the file you chose,
and the header panel says the others aren't shown.

## Keys and mouse

`?` shows the same list in the viewer, and `man voxbox` has it too.

### Menus

The top row is a menubar, like a desktop app's: **File** (open, add a layer, next / previous file, save a PNG,
quit), **View** (zoom, crosshair, panes, time series, graphics, smoothing, radiological), **Display** (colormap,
contrast, brightness, the window box, reset), **Layer** (everything the layers panel does to the selected image:
select, show / hide, opacity, outline, lookup table, follow, restack, make it the base, remove), **Navigate** (go to a
voxel, jump, focus a plane, step slices and volumes), **Panels** (header, sidecar, layers) and **Help** (the keys,
and an About box with the version, how voxbox is drawing, and where to read more).

- Click a title to open its menu; with one open, moving the pointer over another title opens that one instead.
  Click an item to do it, or anywhere else to close the menu.
- From the keyboard, `M` opens the menus, whatever has the focus: `←` `→` switch menus, `↑` `↓` move, a letter goes
  to the next item that starts with it (press it again for the one after), `Enter` picks, and `Esc` (or `M`)
  closes. A letter only highlights an item, so `q` in the File menu goes to Quit without quitting. `M` is the same
  key in every terminal and in the browser. In the file picker `M` is typed into the filter: click a title there.
- Each item shows its key on the right: a menu item and its key do exactly the same thing, so the menus are a way to
  learn the keys. A tick marks settings that are on (crosshair, smoothing, an open panel, …); items that can't do
  anything right now (zoom out outside the zoom view, next file with one file, the sidecar without a `.json`) are
  greyed out.
- In a terminal with images, a pane the open menu overlaps shows half blocks until it closes, marked
  `low res while menu is open` (images are drawn over the text, and would hide the menu).
- `--no-menu` hides the bar and gives the image its row back; `M` still opens the menus, over the header line.

| Key | Action |
|---|---|
| `Tab` / `Shift-Tab` | next / previous pane (and the metadata panel, when open) |
| `1` `2` `3` | focus Axial / Coronal / Sagittal (shows it if hidden) |
| `↑` `↓` | next / previous slice in the active pane |
| `PgUp` `PgDn`, `Home` `End` | ±10 slices; first / last slice |
| `h` `j` `k` `l` | move the cursor one voxel left / down / up / right in the active pane (vim-style; follows the screen, so radiological view too) |
| `←` `→`, `[` `]` | previous / next volume; ±10 volumes (of the selected layer when it is 4D; see [Layers](#layers-overlays-and-label-maps)) |
| `Space`, `<` `>` | play / pause through the volumes of a 4D image; speed and direction (see [Playing through the volumes](#playing-through-the-volumes)) |
| `:` | go to a voxel: type `i j k`, or `i j k t` for a 4D image, then `Enter` (see below) |
| `'` | jump: put the cursor anywhere in the active pane by pressing labels on a grid (see below) |
| `n` / `p` | next / previous file |
| `o` | file picker: filter the files, browse folders (`Tab`), or enter a path or glob |
| `x` / `X` | hide the active pane / show all panes |
| `z` / `Enter` | zoom view on / off for the active pane |
| `m` | lightbox on / off: many slices of the active plane at once (see [Lightbox](#lightbox)) |
| `+` / `-` | zoom in / out (`+` from the normal view opens zoom view at the cursor) |
| `#` | toggle the crosshair |
| `P` | plane colours on / off (on by default): each axis in one colour, everywhere it appears — left–right (x) vermillion, front–back (y) green, up–down (z) blue, as in diffusion colour maps. A crosshair line is drawn in the colour of the plane it shows, and that plane's name in its pane title (`1 Axial`), the orientation letters, the `vox` / `mm` numbers in the footer, the `1 2 3` keys and the gradient compass match (see [Colours of the interface](#terminals-and-image-quality)) |
| `t` | time-series plot on / off (4D) |
| `c` / `C` | next / previous colormap: gray, hot, inferno, viridis, cool-warm (of the selected layer) |
| `w` / `W` | more / less contrast (narrower / wider window) of the selected layer |
| `b` / `B` | brighter / darker |
| `r` | reset the window to the automatic range |
| `L`, then `Tab` | the window box under the layers panel: fine steps and exact values (see [The window box](#the-window-box)) |
| `R` | radiological ↔ neurological convention |
| `i` | header panel (NIfTI / MGH fields, a NRRD's fields, an MRtrix image's keys, a DICOM series' attributes) |
| `J` | JSON sidecar panel |
| `L` | layers panel |
| `v` / `V` | show / hide the selected layer (the base too) / all layers over the base |
| `g` | images ↔ half blocks |
| `s` | crisp voxels (default) ↔ bilinear interpolation |
| `S` | save what the active pane shows as a PNG, at 1024+ px (in zoom view: the part on screen); see [Snapshots](#snapshots) |
| `M` | menus (see [Menus](#menus)) |
| `a` | add a layer (the file picker; also in the layers panel) |
| `?` | help (on a small terminal, `↑` `↓` `PgUp` `PgDn` `Home` `End` or the wheel scroll it; any other key closes it) |
| `Ctrl-L` | redraw the whole screen (if the terminal ever shows leftovers) |
| `q` / `Ctrl-C` | quit (`Esc` closes panels, the zoom view and the lightbox, and never quits) |

| Mouse | Action |
|---|---|
| click / drag in a pane | put the cursor there (the other panes follow) |
| wheel over a pane | step that pane's slices (in zoom view: zoom at the pointer) |
| right-drag | window: left/right for contrast, up/down for brightness |
| click a menu title on the top row | open that menu (see [Menus](#menus)) |
| click the window in the header | open the window box (`gray 0 ████████ 919`, or the selected layer's) |
| drag / wheel in the window box | move an end of the window, or the whole window; nudge a field (see [The window box](#the-window-box)) |
| click / drag on the time-series plot | go to that volume |
| wheel over the time-series plot | step volumes |
| click / wheel in the panel | focus / scroll it |
| double-click a pane | zoom view on that pane (double-click the zoom view to go back to all panes) |
| click / double-click a lightbox tile | go to that slice / open it in the zoom view |
| click a key in the footer, a panel or the picker | press it (`c` changes the colour map, `? help`, `q quit`, …) |
| double-click in the file picker | go into a folder, or open a file |

Every key the footer, the layers panel and the file picker show is a button: click the key, or its word when the
hint has one key (`colors`, `help`). The button under the pointer is highlighted, in terminals that report mouse
movement. A newcomer can open files, switch panels, change colours, zoom and quit without the keyboard.

Mouse capture blocks the terminal's own text selection. Start with `--no-mouse` to keep it.

### Go to a voxel

`:` opens a prompt in the status line. Type three voxel (slice) indices, `i j k`, separated by spaces or commas, and
press `Enter`: the cursor jumps there. The numbers are the ones the status line shows after `vox` (indices as stored
in the file, counted from 0), the same as `--at vox:I,J,K`. For a 4D image a fourth number picks the volume, also
from 0 (`48 60 32 12`); it applies to the selected layer when that is 4D, as `←` `→` do. Numbers past the end of an
axis go to its last slice or volume. `Esc` cancels.

### Jump to a spot

`'` puts a 5×5 grid over the active pane (the zoomed view, in the zoom view), with a label on each of its 36
intersections: `a` to `z` then `0` to `9`, left to right and top to bottom, so the top-left corner is always `a` and
the bottom-right `9`. Press a label and the cursor moves there at once (the other panes follow). The grid then
covers only the cells around that point, with new labels, so the next key places the cursor more precisely. A
256-voxel slice takes about five keys (six at most) to reach any single voxel.

The pane itself never moves. As soon as you press `'`, a **magnifier** opens beside it, over the other panes (in
the zoom view, over the sidebar). The magnifier shows the grid enlarged, with its labels, while the pane keeps its
view and outlines the area the magnifier shows. The magnifier zooms in further as the grid narrows, usually every
other pick. Clicking in it puts the cursor on that spot. It closes when jump
mode ends, and the other panes come back. If there's no room beside the pane (only one pane shown, or a narrow zoom
view), the pane magnifies in place instead and goes back to how it was when jump mode ends.

Jump mode ends by itself when no key comes for 5 seconds after a pick (`--jump-timeout MS` changes this), leaving
the cursor where it is; the first grid waits until you press something. `Enter` (or `'` again) ends it at once,
`Backspace` takes the last pick back, and `Esc` cancels and puts the cursor back where it was. While the grid is up,
every letter and digit is a label, so `q` doesn't quit. A click ends jump mode and then does what it usually does.

Once the next grid would be under 2 voxels across, there is nothing finer to pick, so jump mode ends with that pick
straight away. That last pick can't be taken back with `Backspace`: to adjust it, press `'` and pick again.

## Zoom

`z` opens the zoom view for the active pane.

- **Big view:** the zoomed region, resampled to the full resolution of the pane.
- **Sidebar:** an **overview** of the whole slice with the shown region boxed (everything outside the box is
  dimmed), and a card with the zoom factor, the field of view in mm, the size of one voxel on screen, and the view
  centre in world mm.

![zoom view](zoom.png)

| Key / mouse | Action |
|---|---|
| `+` `-`, wheel | zoom in / out ×1.25. Keys zoom around the crosshair; the wheel zooms around the pointer. |
| drag, `Shift` + arrows | pan (drag moves the image with the pointer; arrows move 10% of the view) |
| click | put the cursor there (a click without dragging) |
| double-click | back to all panes |
| click / drag on the overview | jump: centre the view there |
| wheel on the overview | step slices |
| `0` / `f` | back to the whole slice / centre the view on the cursor |
| `↑↓` `←→` | step slices and volumes while staying zoomed |
| `h` `j` `k` `l` | move the cursor; the view pans to keep it on screen |
| `Tab` `1` `2` `3` | zoom another plane (each plane keeps its own zoom and position) |
| `z` / `Esc` | back to all panes |

Zoom runs from ×1 (the whole slice) up to ×64, or until 4 voxels span the view, whichever comes first. Panning stops
at the slice edges. The zoom card says `raw voxels`, `bilinear`, or `averaged` (voxels smaller than a pixel). The
sidebar hides in terminals narrower than 70 columns.

## Lightbox

`m` opens the lightbox for the active plane: evenly spaced slices side by side, as many as fit the screen with each
tile at least 20 columns wide. It shows a whole volume at once, so a quick look is enough to spot motion, ghosting,
wrap-around, a bad brain mask, a missing or corrupt slice, or a wrong field of view.

The tiles are spread over the slices that **hold data**, first and last included. All-zero slices at either end
(padding, or what skull stripping or cropping left) are skipped, unless every slice is empty. The title says how many
slices are shown out of how many, their range and the step (`1 Axial · lightbox · 91/182 · 24 of 146 slices
(21–166) · every 6.3`). Each tile is numbered under it, counting from 1 as the pane titles do. The cursor's slice is
highlighted and has the crosshair. Every tile has the same orientation, so the letters are on the outer border.

| Key / mouse | Action |
|---|---|
| `↑` `↓`, wheel | the next / previous tile (from between two tiles, the nearest one that way) |
| `h` `j` `k` `l`, `PgUp` `PgDn` | move through the grid: left, down, up, right; a row up / down |
| `Home` `End` | the first / last tile |
| `+` / `-` | bigger tiles (fewer columns) / smaller ones (more columns, so more slices) |
| `0` | back to as many tiles as suit the screen |
| `Tab` `1` `2` `3` | the lightbox of another plane |
| click a tile | go to that slice and the point clicked |
| `z` / `Enter`, double-click | open the slice in the zoom view |
| `S` | save the lightbox as it is shown (same slices and columns) as a PNG, at least 1024 px wide: `<file>_<plane>_lightbox.png` |
| `m` / `Esc` | back to all panes |

The display keys work as everywhere else (`c` `w` `b` `r`, `s`, `R`, layers), and so do `←` `→`. On a 4D image, the
lightbox therefore steps through the volumes, a whole volume at a time, and `Space` plays through them. To save lightboxes without the viewer, see
`--snapshot …:lightbox` under [Snapshots](#snapshots).

## Time series (4D)

For a 4D file, a strip under the image plots the voxel under the cursor across every volume, with a marker at the
volume you are on, labelled with its number, its time (when the TR is known) and the voxel's value there. It follows
the cursor as you click, step slices or switch files. Click or drag on it to go to a volume, or scroll over it to step
volumes. `t` hides it (and shows it again); it is also left out when the terminal is too short to spare the rows (under
20 for the image area).

The title gives the voxel's mean, standard deviation (n − 1) and **tSNR** (mean / SD) over all volumes. The bottom
edge gives the volume range, the TR and run length (from the sidecar's `RepetitionTime`, else `pixdim[4]` when its unit
is a time), and the plotted range. NaN and infinite values are left out of the line and the statistics.

### Playing through the volumes

`Space` plays through the volumes like a film: the next volume comes up five times a second, and after the last one
it starts again from the first. Press `Space` again to stop on the volume shown. It works in every view: the panes, the
zoom view and the lightbox all show each volume in turn, and the plot's marker moves along. Watching a run play is a
quick way to spot head motion, signal dropout or a bad diffusion volume.

- `<` / `>` change the speed and the direction, along one scale from 30 volumes a second backward to 30 forward:
  0.5, 1, 2, 3, 5, 8, 12, 20 or 30 a second either way. `<` slows forward playback down; past the slowest speed it
  turns round and plays backward (the volume number counting down, from the first round to the last), faster with
  each press. `>` does the same the other way. They work while playing (**Navigate → Faster / forward** and
  **Slower / backward** in the menu).
- `--fps N` sets the speed playback starts at; a negative N plays backward (`--fps -5`).
- While it plays, the header says so with the direction and speed (`▶ vol 12 of 0–199 · 5/s`, or `◀` backward). The
  plot's bottom edge has a button, `Space ▶ play` or `Space ‖ ▶ 5/s`, that starts and stops it, as does the footer's
  `Space` hint and **Navigate → Play volumes**. Paused, the button shows which way `Space` will play.
- Stepping a volume yourself (`←` `→` `[` `]`, a click or the wheel on the plot, or `:` with a volume) stops playback
  there. So does `Esc`, which then does nothing else: a second `Esc` closes the view as usual. Opening another file
  (`n` `p`) stops it too.
- Playback steps what `←` `→` step: the selected layer's volumes when it is 4D, otherwise the base image's (layers
  that follow the base go along with it).
- In the lightbox, the tiles stay on the slices they showed when playback started, so motion between volumes doesn't
  move them.
- When a frame takes longer to draw than the rate allows (large images, terminal graphics), playback goes as fast as
  drawing does rather than skipping volumes.

### Diffusion: b-values and directions

When the image has a gradient table next to it (`sub-01_dwi.bval` and `sub-01_dwi.bvec` for `sub-01_dwi.nii.gz`, the
FSL text format that dcm2niix and BIDS use), or in it (a NRRD's `DWMRI_*` keys; an MRtrix image's `dw_scheme`; a
DICOM series' b-values and directions, from the standard diffusion attributes or Siemens' own), a **gradients** strip sits under the plot, on the
same columns. A `.bval` / `.bvec` beside the image wins over a table in it:

- a **b-value bar** for every volume, coloured by shell. Shells group the stored values: up to 50 is b0, anything else
  goes to the nearest 100 (so 1485 … 1505 are all the 1500 shell). The title lists the shells and how many volumes
  each has, in the bars' colours;
- the current volume highlighted, with its b-value and direction (as written in the file, i.e. in the image's voxel
  axes) on the bottom edge and in the plot's marker label.

Directions are shown on the images rather than in the strip: each image pane carries a **gradient compass** on its
bottom edge: `g ╲ 71%` is the current direction as an
axis on that view (`─ ╱ │ ╲`, in the view's own screen axes, so it follows radiological display) and how much of
it lies in the plane. Mostly through the plane (under 35%) shows `⊙`. It is an axis, not an arrow: the signal is the
same for g and −g. It explains what the image shows, e.g. the corpus callosum darkens when g lies left–right. The
file's vectors are read in FSL's convention, the way MRtrix reads them (x negated for an image whose affine has a
positive determinant), and shown on the voxel grid the panes draw. Nothing is drawn for b0 volumes, and
only the glyph is shown on a narrow pane.

The strip's bottom edge carries its key (what the bars are, and where the directions are shown) when there is room
for it.

Click, drag or scroll on the strip as on the plot. With more volumes than columns, each column shows the volume a
click there would go to. The strip hides with the plot (`t`) and is the first thing dropped on a short terminal (under
26 rows for the image area). A `.bval` alone gives the bars without the compass; a `.bvec` alone gives the compass, and the strip says there are
no b-values. A table whose length doesn't match
the number of volumes is not drawn; the strip says what is wrong. `--dump` lists the shells, `--dump --json` the whole
table.

## Metadata panels

`i` and `J` open a panel on the right; click its tabs to switch between them. While it has focus,
`↑↓ PgUp PgDn Home End` scroll it. `Tab` moves focus back to the panes and `Esc` closes the panel. The same goes for
the layers panel (`L`): a panel's key focuses it when it is open but the focus is elsewhere (after `1` `2` `3`, say), and
closes it when it has the focus already; the ticked row in the Panels menu closes it either way.

![sidecar panel](metadata.png)

- **Header (`i`).** Every NIfTI header field with its code spelled out (for an MGH, NRRD, MRtrix or DICOM image, the
  fields voxbox derives from its own header), and then that format's own header:
  - format, dimensions, units, datatype, scaling, cal range
  - sform and qform: code names, both matrices, quaternion and qfac, and how voxbox orients the image (with its
    obliquity)
  - `dim_info` (frequency, phase and slice axes), slice order and timing
  - intent, descrip and aux_file, and header extensions (readable ones previewed)
  - file sizes on disk and in memory
  - for a NRRD, its header's fields and `key:=value` pairs; for an MRtrix image, its keys (but not its `comments`); for
    a DICOM series, its main attributes (modality, scanner, series description, protocol, TR, TE, flip angle, transfer
    syntax, lossy compression, how many files and how they are laid out), never patient identifiers
- **Sidecar (`J`).** Starts with the BIDS fields people check first, with units:
  - TR, TE, flip angle, field strength and scanner
  - phase-encoding direction, echo spacing and readout time
  - SliceTiming, summarised as count, range and distinct values

  After that, it lists every field: arrays are summarised and nested objects are indented.
- **Sidecar discovery.** voxbox reads `<name>.json` next to the image. In a BIDS dataset (one with
  `dataset_description.json` above the image) it also applies inherited sidecars, such as `task-rest_bold.json` at
  the root. More specific files override general ones, and each inherited key shows the file it came from.

## Layers: overlays and label maps

Layers are further images drawn over the one you opened (the **base**): a statistical map or mask over an anatomical
image, a segmentation over a T1, an atlas over a normalised scan. Each is looked up through world (mm) coordinates,
so it can be on any grid: a 2 mm z-map over a 0.8 mm T1, a 1 mm `aseg` over a 2 mm EPI. The base is never resampled.

```sh
voxbox T1w.nii.gz --overlay zstat1.nii.gz:lo=3.1,hi=8
voxbox T1w.nii.gz --labels aparc+aseg.mgz:lut=$FREESURFER_HOME/FreeSurferColorLUT.txt,outline
voxbox sub-*/anat/*MNI*T1w.nii.gz --labels atlas.nii.gz:lut=atlas.lut   # the same atlas over every subject
```

- **Overlays** (`--overlay FILE[:OPTS]`) are coloured through a colour map: `hot` by default, over the image's own
  positive range (a signed map's negative tail is left out). **Zero and values below the window's low end are
  transparent**, so `lo` is the threshold. Options:
  `cmap=`, `lo=`, `hi=`, `opacity=` (0–1 or a percentage), `vol=N` (a volume of a 4D file).
- **Label maps** (`--labels FILE[:OPTS]`) colour each integer label from a lookup table; 0 is transparent. Options:
  `lut=` (FreeSurfer `FreeSurferColorLUT.txt` style, or an FSLeyes `.lut`), `outline` (boundaries only),
  `opacity=` (60% by default), `vol=N`. Without `lut=`, images with FreeSurfer names (`aseg`, `aparc`, `wmparc`,
  `synthseg`) use `$FREESURFER_HOME/FreeSurferColorLUT.txt` when it is set (in the browser: the server's,
  `voxbox-server --freesurfer-home`); others get generated colours and show
  label numbers (`#17`). Labels may be stored as integers or floats (`17.0`).
- **4D layers** follow the base's volume when they have as many volumes; otherwise they show their first (or
  `vol=N`). Select one and `←` `→` `[` `]` step its own volume, pinning it there: the base's volume no longer moves
  it, so two series (e.g. two DWI runs) can show different volumes. Select the base to step it alone; `f` in the
  layers panel makes the layer follow the base again. The header and panel give each 4D image's volume (`vol 7 of 0–39`).
- **The status line** shows the selected layer's value at the cursor; with the base selected, the label under the
  cursor of the topmost visible label map (`aseg 17 Left-Hippocampus`).
- Layers stay when you switch files with `n` / `p`, so one atlas or mask can be checked over many subjects. Overlays
  are drawn under label maps; each kind in command-line order.

**The layers panel** (`L`, a tab beside header and sidecar) lists the stack, bottom first, with the selected one's
file, grid (`same grid as the base`, or how it is resampled), volume, lookup table, value at the cursor, and
warnings: a layer that **does not overlap** the base, or is in a **different space** (e.g. MNI over a scan in scanner
space, from the sform / qform codes; scanner and aligned count as the same).

Every key in the table below is also a row of the **Layer** menu, which acts on the selected row without the panel
open or focused (the menu shows the key as `L e`: the panel, then the key). Each of them says in the footer what it
did (`opacity 70% · zstat1.nii.gz`, `seg.nii moved down the stack`, `zstat1.nii.gz is now the base`). That matters
most for the four keys that mean something else outside the panel: `Space` (play), `+` `-` (zoom), `f` (centre) and
`m` (lightbox). The footer's hints also change with the focus.

| Key (panel focused) | Action |
|---|---|
| `↑` `↓`, click | select a row (the base is one of them) |
| `Space`, click its `●` | show / hide it |
| `+` `-` | opacity ±10% |
| `Shift-↑` `Shift-↓` | move it down / up the stack (the base too) |
| `←` `→` | step the selected 4D layer's volume (pins it) |
| `f` | 4D layer: follow the base's volume / pin it to the one shown |
| `m` | make the selected overlay the base (see below) |
| `e` | outline on / off (label maps) |
| `a` | add a layer: the file browser opens in the base image's folder (`Tab`: the session's files; a glob or `Ctrl-O` lists what it finds; `Space` marks several, `Enter` adds them all) |
| `T` | choose a lookup table for the selected label map: the browser lists `.txt`, `.lut` and `.ctbl` files |
| `d` / `Delete` | remove it |

**The display keys act on the selected layer.** `w` `b` `c` `r` and right-drag change the base's window and colour
map while the base is selected (the default), and an overlay's once you select it; the header then names it
(`‹zstat1.nii.gz› hot 3.1…8`). They do nothing on a label map. Outside the panel, `v` shows / hides the selected image
and `V` every layer over the base, for a quick before / after.

**Making a layer the base** (`m`, overlays only): the layer and the base trade places. The panes, header,
time-series plot and `i` / `j` panels then show the new base, and `n` / `p` carry on from it; nothing is reloaded.
Each row keeps its look (colour map, opacity, visibility, place in the stack), while the windows go back to each
image's automatic range. The cursor keeps its world position and every image keeps the volume it showed (layers
that would change are pinned). Label maps can't be the base: it is drawn through a window and colour map.

**The base is a row like the others,** except that it can't be removed: it is the image you opened, and it sets the
grid the panes show (slices, cursor, zoom), whatever its place in the stack. You can hide it (`Space`, or `v` with it
selected: the slice is drawn black and the header says `base hidden`), fade it (`+` `-`), and move it up the stack so
that layers are drawn under it, e.g. a label map seen through a 50% T1. The status line, time-series plot and header
panels still describe it while hidden.

Overlays are nearest-neighbour (trilinear with `s`) and label maps always nearest-neighbour, sampled at screen
resolution, so a fine label map stays sharp over a coarse base. A layer on exactly the base's grid is sampled the way
the base is.

### Layer thumbnails

The panes show every layer blended. Turn on the **layer thumbnails** (`u`, or View ▸ Layer thumbnails; off by
default) and, with layers open and where the screen has room, a strip also shows each image of the stack **on its
own**: one labelled group per image (the base and every layer, bottom first as in the layers panel), each with a
small view of every shown plane through the cursor.

- A layer's thumbnails show it alone over black at **full opacity, even when it is hidden or faded** in the panes,
  so you can see what a mask or map holds without toggling it. The base's show it in its own window and colour map.
  A hidden image's label reads `○ 2 mask · hidden`; the selected image's label is highlighted.
- **Where it goes:** along the bottom, or down the right side, whichever leaves the panes more image. It appears only
  when its thumbnails are big enough to read and the panes keep most of their size: not on a small terminal, and
  not in the zoom view or the lightbox. With the layers panel open it goes along the bottom, under the panes and the
  panel.
- **Click an image's label** to select it (the display keys then act on it). **Click a thumbnail** to select its
  image and focus its plane's pane; once they are current, click or drag in it to move the cursor, as in a pane.
- `u` (View ▸ Layer thumbnails, or `u hide` on the strip's bottom edge) turns the strip on and off; `--strip`
  starts with it on.

### The window box

Under the layers panel, the **window box** adjusts the selected image's window finely or to exact values. It opens
and closes with the panel (`L`), and acts on whichever row is selected, as `w` `b` `r` do: the base, or an overlay.
`Tab` goes from the list to the box (and on to the panes); clicking the window in the header line opens the panel
with the box focused.

```
┏ window · sub-01_T1w.nii.gz ━━━━━━━━━━ gray ┓
┃     ▄    ▁            ▄▂    ▇█         ▅   ┃   histogram of the shown volume
┃    ▇█  ▁▇█▁          ▅██    ██        ▆██  ┃
┃  ┃██████████████████████████████████████┃  ┃   the colour each value is drawn in; ┃ marks lo and hi
┃ [lo 0]  hi 919   centre 459.5   width 919  ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

- **The histogram** is of the image's non-zero voxels (zero is usually background), between their 0.5th and 99.9th
  percentiles, widened to take in the window; the part inside the window is highlighted. Heights are square roots of
  the counts, so tissue stays visible beside a tall peak.
- **The ramp** under it shows the colour each value gets. For an overlay, values below `lo` are transparent (that is
  its threshold) and shown as `·`.
- **The fields** are the window's ends, centre and width. The selected one is in brackets while the box has the focus.

| Key (box focused) | Action |
|---|---|
| `←` `→` | choose a field: lo, hi, centre, width (as they run across the box) |
| `↑` `↓` | turn it up / down by 1% of the window's width (the width: by 1%, around the centre), as the wheel does |
| `Shift-↑` `Shift-↓` | by 10% |
| a digit, `.`, `-` | type a value for the field; `Enter` sets it, `Esc` cancels |
| `Enter` | type a value, starting from the current one |
| `r` | the automatic range (as `r` anywhere) |
| `f` | the full data range (minimum to maximum) |
| `Esc` | back to the list |

Steps are relative to the window, so the narrower it is, the finer they get. A typed value that would put `lo` at or
above `hi`, or a width of 0, is refused and the box says why, with the text kept to fix. The other display keys still
work while the box has the focus (`c` changes the colour map and the ramp follows), but the list's keys don't (`d`
can't remove a layer from here).

| Mouse | Action |
|---|---|
| drag a `┃` | move that end of the window |
| drag between them | move the whole window (brightness) |
| click outside the window | bring its nearer end there (and drag on) |
| wheel over the histogram | nudge the nearer end by 1% |
| wheel over a field | nudge that field by 1% |
| click a field | select it; click it again to type a value |

The footer's hints are buttons too (`↑` `↓` nudge, `r` `f`, `Enter`, `Esc`), so the box needs no keyboard. On a short
terminal the box drops the histogram and keeps the fields, then goes; the panel's key grid gives way before it does.
A label map has no window: the box says so.

## How the image is shown

- **Orientation.** The volume is shown in RAS+ space. It uses the sform if set, else the qform, else pixdim. The
  voxel axes are permuted and flipped to the nearest canonical axes: the base image is never resampled. (Layers are
  looked up through world coordinates; see [Layers](#layers-overlays-and-label-maps).)
  - Oblique acquisitions are flagged in the header with their tilt (e.g. `oblique 12°`).
  - Axial is seen from Superior (anterior up), coronal from Anterior, and sagittal from the Right (nose to the
    right).
  - The default is neurological convention: the subject's left is on screen left. `R` switches to radiological
    (and says so in the footer), `--radiological` starts there.
- **Aspect.** Voxel size (mm) is honoured, so anisotropic voxels look right. Images use the cell size the terminal
  reports. If half blocks look squashed with your font, adjust `--cell-aspect` (cell height / width, default 2).
- **Window.** The display range starts at the 2nd to 99.5th percentile of the first volume's non-zero voxels. Adjust
  it with `w`/`b` or a right-drag, finely or to exact values in the [window box](#the-window-box) (`L`, then
  `Tab`), and reset it with `r`. The header shows the colormap and the current window, with a colour bar of the
  map between its ends when the line has room (`gray 0 ████████ 919`; `gray 0 … 919` on a narrow screen, so the
  warnings at the end of the line always show).
- **Voxels.** Enlarged voxels are shown as they are: crisp squares (nearest neighbour), for QC. `s` or `--smooth`
  switches to bilinear interpolation; the header then shows `bilinear` in amber.
- **Downsampling.** When a slice is larger than its pane, each pixel averages the voxels it covers. That keeps a
  0.8 mm T1 from aliasing into speckle. Zoom in until a voxel is at least 1 px to see them unaveraged.
- **Status line.** The voxel index (as stored in the file), world mm, and the value under the cursor
  (`scl_slope`/`scl_inter` applied).
- **Header line.** File position (`[3/12]`), volume (`vol 3 of 0–39`), dimensions, voxel size, datatype, orientation,
  colormap and window, and the number of sidecar keys (`json 57`) when a sidecar was found: all about the open
  image.
- **Menubar.** The app's name, the menus, and on the right how the terminal draws the panes (`kitty`, `iTerm2`,
  `sixel` or `half-blocks`). With `--no-menu` the name and the renderer go back to the header line.
- **Layout.** voxbox picks a row, column or 2×2 grid (with an info cell) for the panes, whichever shows the most
  image. With layers open, the [layer thumbnails](#layer-thumbnails) take a strip along the bottom or the right
  first, when there is room for them.

## Terminals and image quality

voxbox uses one of two renderers and picks the better one your terminal supports; `g` switches between them while it
runs. `voxbox --detect` shows what it found and the voxbox version, and when it would fall back to half blocks it
says what to change: terminals with image support for your platform (all of them over ssh, where the terminal is on
another machine), tmux getting in the way, or 24-bit colour that ssh didn't pass on. Include its output when reporting
a problem.

- **Images (full resolution).** Used when the terminal confirms it supports the kitty, sixel or iTerm2 image
  protocol: kitty, Ghostty, WezTerm, iTerm2, foot, Konsole and VS Code (see below).
  - Each slice is resampled to the exact pixel size of its pane, keeping mm proportions. The crosshair is drawn at
    screen resolution.
  - kitty images are sent zlib-compressed when the terminal supports it (kitty, Ghostty), which keeps stepping
    through slices fast, also inside tmux. `voxbox --detect` shows it as `kitty zlib`.
  - Choose a protocol with `--graphics kitty|sixel|iterm2`, or turn images off with `--graphics off`.
- **Half blocks (fallback).** Truecolor `▀` characters, two pixels per character cell. This works in any terminal,
  over plain ssh and inside tmux, but resolution is limited to the terminal grid.
  - Terminals that don't advertise truecolor (Apple Terminal, many ssh sessions) get the xterm-256 gray ramp.
  - Force either with `--color truecolor` or `--color 256`.

| Images | Half blocks |
|---|---|
| ![image renderer](screenshot.png) | ![half-block renderer](halfblocks.png) |

A pane drawn in half blocks says so on its bottom edge, `half-blocks · low res`, so a coarse picture is not mistaken
for the data. In a terminal with images, a pane an open menu overlaps shows half blocks until the menu closes (images
are drawn over the text and would hide the menu); its note then reads `low res while menu is open`.

**VS Code's terminal** needs two settings for images:

```json
"terminal.integrated.gpuAcceleration": "on",
"terminal.integrated.enableImages": true
```

Images are sized in terminal cells, not pixels (iTerm2 protocol), so they always exactly fill their place, even after
the font size changes. Without `enableImages`, voxbox uses half blocks and the help screen (`?`) says why. With GPU
acceleration off, half blocks also show thin seams between rows, because the DOM renderer draws `▀` from the font.

While the window is being resized, voxbox waits until the size is stable (150 ms) and then redraws everything once.

**Colours of the interface.** Each colour means one thing: violet marks what responds (a key you can press or click,
the focused pane or panel, the selected row); orange, a picture that is not plainly the data (radiological,
bilinear, oblique, a hidden base); red, an error. Headings are plain bold. With plane colours (`P`, on by default)
the three axes have a colour each — x (left–right, sagittal) vermillion, y (front–back, coronal) green, z (up–down,
axial) blue — chosen to stay apart for red–green colour blindness, and used wherever an axis shows: crosshair lines,
pane names, orientation letters, coordinates, the `1 2 3` keys and the gradient compass. A `██` swatch before a
layer's value or label name (`seg ██ 17 Left-Hippocampus`) is the colour it is drawn in at the cursor, and the
layers panel shows each colour map as a bar. The header and menu bars set their own
text colour, so they read the same on a light terminal background as on a dark one. With `NO_COLOR` set, the
interface uses the terminal's own colours (bold, reverse video and the focused pane's thick border carry what colour
did); the images keep theirs.

## Snapshots

A snapshot is one slice saved as a PNG: its colours (window, colour map, layers), not its voxel values.

**In the viewer**, `S` saves what the active pane (the big view, in the zoom view) shows: the same part of the slice
(in the zoom view only what is on screen), colours, layers, and the crosshair when it is on, without the black margin
around the slice or the orientation letters. It is drawn again at a resolution of its own, not the terminal's: each
voxel a whole number of square pixels (crisp, or bilinear with `s`), at least as many as the pane had on screen and
at least 1024 px on the long side. So half blocks save just as well as images, and zooming in before `S` gives the
voxels more pixels each. The file goes in the working directory as `<file>_<plane>_<slice>.png` (`_t5` for volume 5
of a 4D image, `_zoom` from the zoom view). It never overwrites a file: a second one gets `-2`, then `-3`. The footer
says where it went.

**From the command line**, `--snapshot OUT[:OPTS]` saves a slice at the image's own resolution instead, without the
crosshair, letters or overview box: one square pixel per voxel along the finer in-plane spacing, so anisotropic
voxels keep their proportions in mm (the coarser direction is resampled to match). `scale=N` enlarges each voxel to
an N×N block, which keeps voxels crisp when the PNG is shown larger elsewhere. It saves without opening the viewer. It can be repeated, and it
takes the start-up options: `--at`, `--vol`, `--window`, `--cmap`, `--smooth`, `--overlay`, `--labels`.

| Option | |
|---|---|
| `plane=` | `axial` (default), `coronal` or `sagittal` (`a` `c` `s`, or `1` `2` `3`) |
| `slice=N` | the slice along the plane's normal, counted from 1 as in the pane titles (`91/182`). Default: through the cursor (`--at`, or the centre) |
| `scale=N` | pixels per voxel, 1–64 (default 1). The long side is never more than 8192 px |
| `radio` | radiological convention (left on the right) |
| `lightbox[=N]` | a lightbox: `N` slices (1–256) of the plane, evenly spaced over the slices with data, as in the [viewer](#lightbox). Without `N`: 24, or as many as suit the terminal for `-`. Each tile is drawn as one slice would be (`scale`, `radio` apply to every tile), numbered in its corner. Not with `slice=` |
| `cols=C` | with `lightbox`: `C` columns (default: the fewest that make the picture at least as wide as it is tall) |
| `full` | with `lightbox`: spread the slices over the whole volume, empty ends included |

`OUT` may contain `{stem}` (the file name without `.nii.gz`), `{plane}`, `{slice}` (`lightbox` for a lightbox) and `{vol}`. With several files
it must contain `{stem}`, otherwise each file would overwrite the last. Missing directories are created. `-` draws
the image in the terminal, below the prompt, with the same image protocol the viewer would use (half blocks
otherwise); piped, it writes the PNG bytes instead.

```sh
voxbox T1w.nii.gz --snapshot ax.png:plane=axial,slice=91 --snapshot cor.png:plane=coronal,scale=3
# a mid-sagittal slice of every T1w in a dataset, for a quick QC page
voxbox --snapshot 'qc/{stem}_{plane}.png:plane=sagittal' 'bids/**/anat/*_T1w.nii.gz' --window 0,900
# a thresholded map over the anatomy at a peak, shown in the terminal
voxbox T1w.nii.gz --overlay zstat1.nii.gz:lo=3.1 --at -42,-20,10 --snapshot -:plane=coronal
# QC: an axial and a sagittal lightbox of every T1w, and the mask over one in the terminal
voxbox --snapshot 'qc/{stem}_{plane}.png:plane=axial,lightbox' --snapshot 'qc/{stem}_{plane}.png:plane=sag,lightbox=12,cols=6' 'bids/**/anat/*_T1w.nii.gz'
voxbox T1w.nii.gz --overlay brain_mask.nii.gz:cmap=hot,opacity=0.4 --snapshot -:lightbox
```

Files that can't be read or drawn (a `slice=` past the end, say) are reported on stderr, the others are still
saved, and the exit status is 1.

## Sharing a link

`Y` (File → Copy link to this view) copies a link that opens what the viewer shows in the web viewer: the file, its
layers (with their colour maps, thresholds, opacity, outlines), the cursor, the volume, the colour map and the
window. The cursor is given as the file's own voxel indices (`at=vox:I,J,K`, as the status bar's `vox` shows them):
whole numbers, never negative, and easy to go to by hand with `:`. A link typed by hand may also give a world
position in mm (`at=X,Y,Z`), as `--at` does. Paste it in a chat or a QC report; whoever opens it gets the same view.

```
https://voxbox.lab.org/?open=/data/bids/sub-01/func/sub-01_task-rest_bold.nii.gz&at=vox:32,28,19&vol=12&cmap=hot
```

The parameters are the command line's options, written the same way: `open` (may repeat), `overlay`, `labels`,
`at`, `vol`, `cmap`, `window`. A link names files the web viewer can reach:

- on the server it is served from ([voxbox-server](../crates/voxbox-server/README.md)), by their paths there (or
  `/NAME/…` for a folder shared with `--mount NAME=DIR`);
- at `https://` URLs whose server allows CORS (any copy of the web viewer, also
  <https://dheshanm.github.io/voxbox/?open=https://…>).

Files dropped on a page can't be linked to.

In the terminal, `Y` copies a link when it knows the server's address: `VOXBOX_SHARE_URL=https://voxbox.lab.org`
(and, for a server with `--mount`, `VOXBOX_SHARE_MOUNTS=bids=/data/bids` to say how its names map). Without it, `Y`
copies the command that opens the same view in the terminal, with absolute paths, for a colleague on the same
machine or cluster:

```sh
voxbox /data/bids/sub-01/func/sub-01_task-rest_bold.nii.gz --labels=/data/fs/aparc+aseg.mgz:outline --at=vox:32,28,19 --vol=12 --cmap=hot
```

Either goes to the clipboard of the terminal you sit at through OSC 52, which works over ssh (inside tmux it needs
`set -g set-clipboard on`).
`--link` prints the links for files instead, with the start-up options, without opening the viewer:

```sh
export VOXBOX_SHARE_URL=https://voxbox.lab.org
voxbox --link --labels aparc+aseg.mgz:outline sub-*/anat/*_T1w.nii.gz    # one link per file, for a QC table
```

## Scripting with `--dump --json`

`--dump` prints what voxbox read from each file as text (no TUI); `--dump --json` prints it as one JSON object per
line (JSON Lines): every header field, the affine and where it came from, the derived orientation, the canonical
grid, the number of volumes, volume 0's range and percentiles, and the merged sidecar (`null` without one). It takes
the same files, directories and globs as the viewer; unreadable files are reported on stderr and make the exit status
1.

```sh
# orientation and voxel size of every T1w in a dataset
voxbox --dump --json bids/ | jq -r 'select(.file | test("T1w")) | [.file, .orientation.code, (.canonical.spacing | join("x"))] | @tsv'
# oblique acquisitions
voxbox --dump --json bids/ | jq -r 'select(.orientation.oblique) | "\(.file)  \(.orientation.obliquity_deg)°"'
# series whose sidecar TR disagrees with pixdim[4]
voxbox --dump --json 'bids/**/*_bold.nii.gz' | jq -r 'select(.sidecar.fields.RepetitionTime as $tr | $tr and $tr != .pixdim[4]) | .file'
```

## Shell completions and man page

voxbox prints both itself, so they always match the installed version:

```sh
voxbox --completions bash > ~/.local/share/bash-completion/completions/voxbox
voxbox --completions zsh  > ~/.zfunc/_voxbox            # with fpath+=(~/.zfunc) before compinit
voxbox --completions fish > ~/.config/fish/completions/voxbox.fish
mkdir -p ~/.local/share/man/man1 && voxbox --man > ~/.local/share/man/man1/voxbox.1   # then: man voxbox
```

`elvish` and `powershell` work too. Each release also has them pre-generated in `voxbox-<version>-extras.tar.gz`
(`completions/` and `man/voxbox.1`).

## Roadmap

- **Sidecar search.** Filter keys by name in the sidecar panel.
