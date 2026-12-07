# voxbox in the browser

The voxbox viewer as a web page, with the same UI, keys and mouse as in the terminal. It starts on the same welcome
screen. Drop NIfTI / MGH files (or a whole folder) anywhere on the page, or press `o` (or File → Open): the file
picker starts with "files from this computer…" and "a folder from this computer…", which open the browser's file
chooser. The same rows are in every picker: Add layer (`a`) adds what you choose as layers, and a labels layer's
colour table (`T`) takes the table you choose. Dropping files while a picker is open does what that picker is for.

Files are read inside the browser tab (WebAssembly) and are never uploaded: the page is static and has no server
side. Sidecars beside an image (`.json`, `.bval`, `.bvec`, the `.img` of a `.hdr`) are found when they are dropped
with it, for example by dropping the folder that holds them.

## Build and run

Needs the wasm target and [trunk](https://trunkrs.dev):

```sh
rustup target add wasm32-unknown-unknown
brew install trunk            # or: cargo install trunk

cd web
trunk serve --release         # http://localhost:8080, rebuilt on change
trunk build --release         # static site in web/dist/
```

`web/dist/` is the whole site (an `index.html`, a `.js` loader and a `.wasm`). Any static host serves it: GitHub Pages,
an S3 bucket, `python3 -m http.server`, a lab web server.

## How it fits together

- `voxbox` (the library) is built without its default `tui` feature: no crossterm, terminal queries or threads.
- Text is drawn by [Ratzilla](https://github.com/ratatui/ratzilla)'s WebGL2 backend from the same `voxbox::ui` code.
- Full-resolution slices go to `<canvas>` elements laid over the panes (`src/overlay.rs`), from the canvas output of
  `voxbox::render::gfx` (the terminal build sends the same images through kitty / sixel / iTerm2).
- Dropped and chosen files live in memory (`voxbox::vfs`); `index.html` reads them and calls `voxbox_add` /
  `voxbox_open`, which hands them to `App::on_device_files`. The picker's "from this computer" rows set
  `App::want_device`, and the page opens the browser's chooser (`voxbox_choose`) while the key or click that asked
  is still being handled, as browsers require.
- `src/keys.rs` turns page events into the terminal app's key and mouse events; `src/main.rs` is the terminal app's
  main loop, driven by those events and timers.
- Snapshots (`S`) are downloaded instead of written to a folder.

## Limits

- A load runs on the page's thread, so the page pauses while a large `.nii.gz` is decompressed (a loading frame
  shows first). Moving loads to a Web Worker would fix that.
- WebAssembly memory is 4 GB: the compressed files dropped plus the volume open must fit.
- `q` can't close a tab; it says so instead.
