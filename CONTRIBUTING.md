# Contributing

Issues and pull requests are welcome. voxbox is pure Rust and needs no image data to develop against: the
`synth` example writes phantom volumes, and the tests generate their own. Everything below works on any OS
(macOS included).

Files that load wrongly are especially useful: odd orientations, obliques, unusual datatypes, other scanners'
sidecars. A `--dump` of the file (header and derived orientation as text, no voxel data) is usually enough to
reproduce a bug, so a report doesn't need to include the image itself.

## Build and test

```sh
cargo test                                               # reader/orientation tests + insta frame snapshots
cargo clippy --all-targets
cargo run --release --example synth -- scratch           # phantom_t1, phantom_bold (4D) + .json, phantom_dwi + .bval .bvec
cargo run -- scratch/phantom_t1.nii.gz                   # the TUI on the phantom
cargo run -- --dump scratch/phantom_t1.nii.gz            # what voxbox read, as text
```

`scratch/` is gitignored.

`crates/voxbox-core/tests/vol.rs` writes the same synthetic anatomy in seven storage variants and checks that every one canonicalises
to the identical RAS volume, with the left marker on the correct side of the screen:

- RAS, LAS, LPS, permuted axes, and flipped axes
- NIfTI-1 and NIfTI-2
- little and big endian
- single files and `.hdr`/`.img` pairs, gzipped and plain

`nrrd.rs` does the same for NRRD (raw, gzip and ASCII data; attached and in a file of its own; RAS, LAS and LPS; the
volume axis first or last; a `.nhdr` over a `.nii.gz`) and checks `DWMRI_*` gradient tables. `mif.rs` does the same
for MRtrix (layouts with axes permuted, stored backwards and the volumes fastest; `.mif`, `.mif.gz`, `.mih` with one
or two data files; scaling; `Bit` masks) and checks `dw_scheme` directions and that `comments` stay hidden.
`dicom.rs` writes DICOM with dicom-rs (classic slices in explicit and implicit VR, deflated and RLE-compressed (its
encoder is in the test), echoes, per-slice rescaling, a Siemens mosaic, an enhanced multi-frame file with diffusion
encoding, a cine, several series in one folder) and checks that every voxel is the phantom at the world position
voxbox gives it; also the sign of decoded 12-bit values, the `Lossy` flag, the browser's one row per series, and that
JPEG-LS, 12-bit JPEG Extended and DICOMDIRs are refused with a reason. (JPEG and JPEG 2000 can't be written here:
they are checked on real files, below.)

`crates/voxbox/tests/render.rs` snapshots whole frames as text (image cells show as half blocks, so these pin
layout, titles, labels and status lines; image content is covered by `vol.rs`). UI changes show up as insta snapshot diffs:
review them with `cargo insta review` (or accept the `.snap.new` files once you have checked them).
`sidecar.rs` covers sidecar discovery and BIDS inheritance. `layers.rs` covers layers: a copy of the base
drawn as a layer must reproduce it pixel for pixel, off-grid layers are checked against world coordinates in every
plane and both conventions, plus label tables, the layers panel keys, loading and MGH / MGZ reading.

## Testing against real data

To check every image under a directory tree (a BIDS dataset, say: NIfTI, MGH, NRRD, MRtrix, and one file per DICOM
series) loads and renders every plane, or is refused for a reason voxbox states ("… is not supported"):

```sh
VOXBOX_DATA=/path/to/data cargo test --release --test real -- --nocapture
```

Three more checks run on the same tree when it has what they compare against:

- **NRRD gradients**: a NRRD whose `DWMRI_*` table has FSL `.bval` / `.bvec` files beside it must agree with them
  (b-values, and directions up to sign in the voxel frame).
- **DICOM against dcm2niix**: a folder of DICOM series with dcm2niix's conversions in a `dcm2niix/` folder beside
  them, named by series number first, must read as the same image: the same grid in the same place, every voxel of the
  first and last volume, and the gradients. dcm2niix splits echoes into files of their own; they are matched one per
  echo. To make the references:

  ```sh
  dcm2niix -z y -b y -f '%s_%d_%e' -o dcm2niix <the DICOM folder>
  ```

  A conversion known to be wrong (dcm2niix stacks a 3-plane localizer's planes as parallel slices) can be kept in a
  folder below `dcm2niix/`, where it isn't compared.
- **Compressed DICOM against its uncompressed twin**: a losslessly compressed file named like pydicom's test files
  (`MR_small_RLE.dcm`, `MR_small_jp2klossless.dcm`, `MR2_J2KR.dcm`, `emri_small_big_endian.dcm`, …) must read voxel for
  voxel as its twin (`MR_small.dcm`, `MR2_UNCR.dcm`, …) found anywhere in the tree. Keep each file in a folder of its
  own: the files of such a family share one Series Instance UID, so side by side they open as one series.

Nothing is copied, and the tests pass (skip) when `VOXBOX_DATA` is unset. Real data never goes into the repo.

## Looking at a frame without a terminal

```sh
FILE=scratch/phantom_bold.nii.gz KEYS="3 z Right" cargo run --example peek   # one frame as text
FILE=scratch/phantom_t1.nii.gz scripts/shot.sh /tmp/frame.png                # one frame as PNG (headless Chrome)
FILE=scratch/phantom_t1.nii.gz GRAPHICS=1 scripts/shot.sh /tmp/frame.png     # …with the image renderer
FILE=scratch/phantom_t1.nii.gz cargo run --release --example gfxbench         # ms per redraw, per protocol
```

`peek` also takes `COLS`, `ROWS` (default 160×48), `FORMAT=html` and `ARGS` (voxbox start-up options, e.g.
`ARGS="--at -10,20,5 --vol 3"`, with `--overlay` / `--labels` layers loaded). `KEYS` is a space-separated list:
single characters, or `Enter Esc Tab BackTab Space Up Down Left Right PgUp PgDn Home End F10`. `GRAPHICS=1` emulates
an iTerm2-capable terminal at 10×20 px cells: the frame shows exactly the pixels voxbox would send. With `OUTDIR=dir`,
`|` in `KEYS` ends a frame: each is written to `dir/000.html`, `001.html`, … from one load. `shot.sh` needs Chrome or
Chromium (set `CHROME=` if it is not found); with `HTML=frame.html` it photographs a frame already written.

The README's GIF and stills come from one open subject (AOMIC-PIOP1, CC0), not from the phantoms. After a UI change,
make them again with `scripts/demo-data.sh && scripts/demo.sh` (about 75 MB into `scratch/aomic`; needs `gifski`).

## Deploying a test build

A cluster or server needs no Rust toolchain. `.cargo/config.toml` links the musl targets with Rust's bundled
`rust-lld`, so cross-compiling needs no extra linker or Docker:

```sh
rustup target add x86_64-unknown-linux-musl   # or aarch64-unknown-linux-musl
cargo build --release --target x86_64-unknown-linux-musl
scp target/x86_64-unknown-linux-musl/release/voxbox cluster:/tmp/voxbox-test
```

Local builds carry the commit they were built from, so test binaries can be told apart: `voxbox 0.6.0+79.g835e7c7`
is commit `835e7c7` (`git show 835e7c7`), the 79th on its branch. With uncommitted changes to the app's sources it
is `0.6.0+79.g835e7c7.dirty.50b8ecc`, the last part a hash of those sources: builds of the same edits match (an
x86_64 and an aarch64 build, say), builds of different edits don't. It comes from git as you build (`build.rs`) and
nothing is written to the source tree. Builds with `VOXBOX_RELEASE=1` (as in CI), crates.io installs, `cargo install
--git` and copies without git show just the version.

## Releasing

`.github/workflows/release.yml` runs when a `v*` tag is pushed. It:

1. checks that the tag matches the version in the root `Cargo.toml` (tag `v0.1.0` needs `version = "0.1.0"` under
   `[workspace.package]`: all four crates share it, so bump it there, and in the `voxbox-core` line under
   `[workspace.dependencies]` (`version = "=0.1.0"`, which crates.io needs; cargo refuses to build until they match))
2. runs `cargo test --locked` on Linux and on macOS, and checks that the web viewer still compiles for wasm32
3. builds, with `VOXBOX_RELEASE=1`, static `x86_64` and `aarch64` musl binaries (Linux job) and `aarch64` and
   `x86_64` macOS binaries (macOS job, Apple silicon runner; the `x86_64` one is cross-compiled)
4. smoke-tests the Linux x86_64 and macOS aarch64 binaries: `--version`, then `--dump` on phantoms written by the
   `synth` example (and `--link` on Linux)
5. builds the web viewer with trunk, then static `voxbox-server` binaries with it built in (Linux job, with
   `scripts/build-server.sh`, the same as a local build), and
   smoke-tests one: its API on the phantoms, a denied path, the page
6. runs the Linux x86_64 binary to write the shell completions and the man page into
   `voxbox-<tag>-extras.tar.gz` (`voxbox-dev-extras.tar.gz` on a dry run)
7. collects both jobs' binaries, writes `SHA256SUMS` and publishes a GitHub release with notes generated from the
   commits since the last tag
8. publishes `voxbox-core` and then `voxbox` to crates.io (`cargo publish --workspace`), once it is set up (below).
   `voxbox-web` and `voxbox-server` are `publish = false`

The release files are `voxbox-x86_64-unknown-linux-musl`, `voxbox-aarch64-unknown-linux-musl`,
`voxbox-aarch64-apple-darwin`, `voxbox-x86_64-apple-darwin`, `voxbox-server-x86_64-unknown-linux-musl`,
`voxbox-server-aarch64-unknown-linux-musl`, `voxbox-<tag>-extras.tar.gz` (completions for bash, zsh,
fish, elvish and PowerShell, and `man/voxbox.1`) and `SHA256SUMS`. The macOS binaries are not signed or notarized.

The same tag also starts `.github/workflows/pages.yml`, which checks the version the same way, builds the web viewer
with trunk (`trunk build --release --public-url ./`, relative paths because the site lives under `/voxbox/`) and
deploys it to GitHub Pages: <https://dheshanm.github.io/voxbox/>. It runs apart from the release, so one can fail
without the other. Run it by hand (`gh workflow run pages.yml --ref master`) for a dry run that attaches the site to
the run as the `voxbox-web` artifact instead of deploying it.

It needs a one-time setup in the repository's settings: Pages → Source **GitHub Actions**, and Environments →
`github-pages` → Deployment branches and tags → add a tag rule `v*`. Without the tag rule the deploy job fails with
"Tag vX.Y.Z is not allowed to deploy to github-pages due to environment protection rules".

### crates.io

`voxbox` is on crates.io so that `cargo install voxbox` and `cargo binstall voxbox` work (`[package.metadata.binstall]`
in its manifest points binstall at the release's binaries). `voxbox-core` is published only because `voxbox` needs it:
its description and docs say it has no stable API, and `voxbox` depends on exactly the same version (`=`).

A crate version on crates.io can't be replaced, only yanked (`cargo yank --version 0.1.0 voxbox`), so a mistake is
fixed with the next patch version. Before tagging, check that both crates package and build on their own:

```sh
cargo publish --workspace --dry-run    # packages voxbox-core and voxbox and builds them as crates.io would
```

The release workflow's `crates-io` job publishes with crates.io's trusted publishing (no token stored in GitHub). Its
one-time setup:

1. publish the first version by hand: `cargo login` (a token from <https://crates.io/settings/tokens>), then
   `cargo publish --workspace` from the tagged commit, after the GitHub release is up
2. on crates.io, for **each** of `voxbox-core` and `voxbox`: Settings → Trusted Publishing → add GitHub, repository
   `dheshanm/voxbox`, workflow `release.yml`
3. in the GitHub repository: Settings → Secrets and variables → Actions → Variables → `CRATES_IO_PUBLISH` = `true`

Until the variable is set, the job is skipped and releases go to GitHub only.

The man page's KEYS section is generated from the in-app help table (`HELP` in `crates/voxbox-core/src/ui/mod.rs`), so a new key only
needs adding there.

### Steps

```sh
# 1. bump the version in the root Cargo.toml (here to 0.1.0, in [workspace.package] and voxbox-core's "=0.1.0"),
#    then refresh Cargo.lock: CI builds with --locked
cargo build
cargo test && cargo clippy --all-targets
cargo publish --workspace --dry-run

# 2. commit everything that belongs to the release, including Cargo.lock
git commit -am "release v0.1.0"

# 3. tag that commit and push both; the tag push starts the release workflow
git tag v0.1.0
git push origin master v0.1.0

# 4. follow the run; the release appears under Releases when it finishes (and on crates.io, once set up)
gh run watch "$(gh run list --workflow release.yml --limit 1 --json databaseId --jq '.[0].databaseId')"
gh release view v0.1.0
```

Release notes can be edited afterwards with `gh release edit v0.1.0 --notes-file NOTES.md` (or on GitHub).

### Dry run

To check a release build without publishing anything, run the workflow by hand: "Run workflow" on the release
action in GitHub, or

```sh
gh workflow run release.yml --ref master
```

That runs the same tests, builds and smoke test, skips the version check and the publish step, and attaches the
binaries and `SHA256SUMS` to the run as the `voxbox-binaries` artifact (`gh run download <run-id>`).

### If the release run fails

Publishing is the last step, so a failed run publishes nothing. (If only the `crates-io` job fails, the GitHub
release is already out, and `voxbox-core` may be too: don't move the tag. From the tagged commit, publish by hand
whichever is missing, `cargo publish -p voxbox-core` and then `cargo publish -p voxbox`.) Fix the problem, then move the tag to the fixed
commit and push it again:

```sh
git tag -d v0.1.0 && git push origin :refs/tags/v0.1.0    # delete the tag locally and on GitHub
# fix, commit, push master
git tag v0.1.0 && git push origin v0.1.0
```

Common causes:

- **`tag vX != Cargo.toml vY`**: the version wasn't bumped, or was bumped in a commit other than the tagged one.
- **`cargo test --locked` fails on the lock file**: `Cargo.lock` wasn't refreshed or committed after the version
  bump. Run `cargo build` and commit `Cargo.lock`.
- **Smoke test fails**: it expects `--dump` to report `orientation LAS -> RAS` for `phantom_t1` and `volumes 40`
  for `phantom_bold`. If you change the phantoms in `crates/voxbox-core/examples/synth.rs` or the `--dump` format, update those lines
  in the workflow.

Don't move a tag whose release was already published: people may have downloaded it. Release the fix as the next
patch version instead.

## Code layout

Four crates in one workspace, sharing one version (`[workspace.package]` in the root `Cargo.toml`):

- `crates/voxbox-core`: the viewer itself (reading, rendering, UI, app state). No terminal or browser code: it takes
  its own key and mouse events (`input.rs`) and draws into a ratatui buffer; full-resolution images go to whatever
  `gfx::TermOutput` the host supplies, or to canvases.
- `crates/voxbox`: the terminal app, the `voxbox` binary: command line, crossterm, terminal graphics.
- `crates/voxbox-web`: the web viewer (wasm32 only; see its README).
- `crates/voxbox-server`: the web viewer served next to data, for links that open files on a server (axum; see its
  README). The viewer is built in with `--features embed-web`, after `trunk build` in `crates/voxbox-web`:
  `scripts/build-server.sh` does both, as the release does.

A plain `cargo build` / `cargo test` / `cargo run` covers the first two (the terminal app); add `-p voxbox-server`
for the server (`cargo test -p voxbox-server`; `scripts/build-server.sh` for a binary with the viewer built in). `cargo clippy --workspace --all-targets` checks all four.

| Path | What |
|---|---|
| `crates/voxbox-core/src/vol/` | reading: NIfTI-1/2 and Analyze (`nifti.rs`), FreeSurfer MGH / MGZ (`mgh.rs`), NRRD (`nrrd.rs`), MRtrix (`mif.rs`), DICOM series and their pixel codecs (`dicom.rs`), affine and canonical RAS orientation (`orient.rs`), JSON sidecars and BIDS inheritance (`sidecar.rs`), diffusion gradient tables (`gradients.rs`), synthetic volumes for tests and the `synth` example (`synth.rs`) |
| `crates/voxbox-core/src/files.rs` | command-line and picker arguments → image files (directories searched, globs expanded) |
| `crates/voxbox-core/src/vfs.rs` | where files come from: the disk, files held in memory (the browser), remote folders listed on demand |
| `crates/voxbox-core/src/link.rs` | shared links: a view ↔ the web viewer's query (`?open=…&at=…`) |
| `crates/voxbox-core/src/load.rs` | background loading, so a large `.nii.gz` doesn't freeze the viewer |
| `crates/voxbox-core/src/render/` | volumes → pixels: slice extraction (`slice.rs`), viewport (`view.rs`), fitting (`fit.rs`), resampling (`resample.rs`), RGB rasters with overlays (`raster.rs`), layers over the base: world-space sampling, lookup tables, compositing (`layer.rs`), colour maps (`cmap.rs`), half blocks (`halfblock.rs`) and full-resolution images with their cache (`gfx.rs`) |
| `crates/voxbox-core/src/input.rs` | key and mouse events, as the app takes them (each host converts its own) |
| `crates/voxbox-core/src/action.rs` | the global actions shared by keys and the menubar (`Action`, `Action::from_key`) and the menus' contents (`MENUS`) |
| `crates/voxbox-core/src/app/` | app state and key / mouse handling (no drawing, no I/O; the module doc in `mod.rs` describes it). `App` holds its state in groups: `nav` (cursor, volume, panes), `layout` (zoom, lightbox), `display`, `stack` (layers), `files` (and the picker), `panels`, `winbox`, `modes` (go-to, jump), `playback`, `pointer` (mouse), `req` (what the host is asked to do) and `host` (what the host set up). Its methods are split by what they act on: `files.rs`, `picker.rs`, `layers.rs`, `panes.rs`, `views.rs`, `window.rs`, `goto.rs`, `play.rs`, `keys.rs` (`App::act` carries out an `Action`), `menu.rs`, `mouse.rs`, `hits.rs` |
| `crates/voxbox-core/src/ui/` | ratatui drawing: pane grid (`panes.rs`), zoom view (`zoom.rs`), metadata panel (`meta.rs`), time-series plot (`timeseries.rs`) and gradients strip (`gradients.rs`), layers panel (`layers.rs`), layer thumbnails strip (`strip.rs`), file picker (`picker.rs`), menubar and menus (`menu.rs`), theme |
| `crates/voxbox-core/src/dump.rs`, `snapshot.rs` | `--dump` output (text and `--json`); snapshots as PNG images |
| `crates/voxbox/src/main.rs` | the terminal app's main loop |
| `crates/voxbox/src/cli.rs` | command-line options and their parsers (shared by `main.rs`, the tests and `peek`) |
| `crates/voxbox/src/term.rs` | terminal graphics (kitty, sixel, iTerm2 through ratatui-image): detection and encoding |
| `crates/voxbox/src/events.rs`, `print.rs`, `detect.rs` | crossterm events → the app's; `--snapshot -` in the terminal; `--detect` |
| `crates/voxbox-server/src/share.rs` | what the server shares and how links name it: roots, mounts, denied folders, listings |
| `crates/voxbox-server/src/lib.rs`, `web.rs` | the API (`info`, `list`, `raw`) and the web viewer's files |
| `crates/*/tests/`, `crates/*/examples/` | each crate's tests; examples `synth` (core: phantom volumes), `peek` (frames without a terminal) and `gfxbench` (redraw timing) |
| `scripts/shot.sh` | one frame as a PNG via headless Chrome |
| `scripts/demo-data.sh`, `scripts/demo.sh` | the README's GIF and stills, from one AOMIC subject |
| `crates/voxbox-core/build.rs` | the version of local builds, from git: the commit, and a hash of uncommitted changes |
