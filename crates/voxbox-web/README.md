# voxbox in the browser

The voxbox viewer as a web page, with the same UI, keys and mouse as in the terminal. It starts on the same welcome
screen. Drop NIfTI, MGH, NRRD, MRtrix or DICOM files (or a whole folder) anywhere on the page, or press `o` (or File → Open): the file
picker starts with "files from this computer…" and "a folder from this computer…", which open the browser's file
chooser. The same rows are in every picker: Add layer (`a`) adds what you choose as layers, and a labels layer's
colour table (`T`) takes the table you choose. Dropping files while a picker is open does what that picker is for.

Files are read inside the browser tab (WebAssembly) and are never uploaded: the page is static and has no server
side. The files an image needs beside it (`.json`, `.bval`, `.bvec`, the `.img` of a `.hdr`, a `.nhdr`'s or `.mih`'s data file,
the other files of a DICOM series) are found when they are dropped with it, for example by dropping the folder that
holds them.

## Links

A link to the page can say what to open, with the command line's options as its query:
`?open=https://host/sub-01_bold.nii.gz&at=vox:32,28,19&vol=3&cmap=hot&overlay=…:lo=3.1&labels=…:outline&window=0,900`.
`Y` (File → Copy link to this view) copies one for what the viewer shows, and the address bar follows the view
(a moment after it stops changing; the address is replaced, so Back still leaves the page): the tab's URL can be
copied, bookmarked or reloaded as it is. Files dropped on the page can't be linked
to; files at `https://` URLs can, if their server allows CORS. The files an image needs beside it are found there
too: the `.json`, `.bval` and `.bvec`, the other half of a `.hdr` / `.img` pair, and the data file(s) a `.nhdr` or
`.mih` header names (looked for once the header is in). There is no folder listing, though: no BIDS inheritance, and a
DICOM file opens on its own rather than with the rest of its series. Served by
[voxbox-server](../voxbox-server/README.md), the page also opens, browses and links to the server's own files, by
their paths there.

## Build and run

Needs the wasm target and [trunk](https://trunkrs.dev):

```sh
rustup target add wasm32-unknown-unknown
brew install trunk            # or: cargo install trunk

cd crates/voxbox-web
trunk serve --release         # http://localhost:8080, rebuilt on change
trunk build --release         # static site in crates/voxbox-web/dist/
```

`dist/` is the whole site: an `index.html`, the viewer (a `.js` loader and a `.wasm`) and its worker
(`worker.js`, `worker_bg.wasm`). Any static host serves it: GitHub Pages, an S3 bucket, `python3 -m http.server`, a
lab web server. By default the page loads them from the host's root (`/voxbox-web-….js`); to serve the site from a
subfolder (`https://host/voxbox/`), build it with relative paths: `trunk build --release --public-url ./`.

Each release tag deploys it to <https://dheshanm.github.io/voxbox/> (`.github/workflows/pages.yml`, see
[CONTRIBUTING.md](../../CONTRIBUTING.md#releasing)).

## How it fits together

- The viewer is `voxbox-core`, the library the terminal app is built on too: no crossterm, terminal queries or
  threads.
- Text is drawn by [Ratzilla](https://github.com/ratatui/ratzilla)'s WebGL2 backend from the same `voxbox_core::ui` code.
- Full-resolution slices go to `<canvas>` elements laid over the panes (`src/overlay.rs`), from the canvas output of
  `voxbox_core::render::gfx` (the terminal build sends the same images through kitty / sixel / iTerm2).
- Dropped and chosen files live in memory (`voxbox_core::vfs`). Small ones (sidecars, gradient and colour tables) are
  copied in at once (`voxbox_add`). Images are only named (`voxbox_add_lazy`): the page keeps their file handles,
  and when one is opened, the worker (`src/bin/worker.rs`) reads and decompresses it off the page's thread, with the
  terminal app's own multi-member gzip reader (`voxbox_core::gz`; the browser's `DecompressionStream` rejects gzip files
  of several members). Its progress moves the loading gauge. The bytes are then copied in over a few frames, parsed,
  and let go of again. `voxbox_open` hands the paths to `App::on_device_files`. The picker's "from this computer" rows set
  `App::want_device`, and the page opens the browser's chooser (`voxbox_choose`) while the key or click that asked
  is still being handled, as browsers require.
- `src/keys.rs` turns page events into the terminal app's key and mouse events; `src/main.rs` is the terminal app's
  main loop, driven by those events and timers.
- Snapshots (`S`) are downloaded instead of written to a folder.
- Remote files (`voxbox_core::vfs::set_remote`): the server's, when `api/v1/info` answers, and `/@https/host/…` for
  URLs. They are listed only when needed (`voxbox_list` in `index.html`, answered by `voxbox_listed`): a folder before
  the browser shows it, a typed path or glob (recursively) before it is searched, and the folders around an image
  before it loads, so its sidecars and gradient tables (`voxbox_core::vol::companions`) are fetched with it. The
  worker downloads them (`{id, url}`), decompressing as the bytes arrive. With a server, dropped files live under
  `/@device`, apart from the server's paths.
- A link's query is read once the page knows whether a server is behind it (`voxbox_start`, `voxbox_core::link`);
  `Y` puts a link on the clipboard (`voxbox_copy`; where the page may not, over plain http, it shows it to copy).

## Limits

- Parsing a loaded image still runs on the page's thread: a short pause once the gauge is full (about 0.2 s for a
  400 MB DWI). Decompressing, the slow part, is in the worker.
- WebAssembly memory is 4 GB: the volume open (and, briefly while it is parsed, a second copy) must fit. Compressed
  files stay out of it, held by the page as file handles.
- Without Web Workers (or if the worker can't start), the page reads files itself and voxbox decompresses them on
  the page's thread, as it used to: it works, but pauses during large loads.
- `q` can't close a tab; it says so instead.
