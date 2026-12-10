# voxbox-server: links that open your data

`voxbox-server` serves voxbox's web viewer next to your data, so that a link pasted in Teams or Slack opens a file
that lives on the server, in the browser, the way you were looking at it:

```
https://voxbox.lab.org/?open=/data/bids/sub-01/anat/sub-01_T1w.nii.gz&labels=/data/bids/derivatives/fs/sub-01/mri/aparc%2Baseg.mgz:outline&at=vox:90,108,90
```

In the viewer, `Y` (File → Copy link to this view) copies such a link for what it shows: the file, its layers, the
cursor's position, the volume, the colour map and the window. Whoever opens it gets the same view. The file browser
(`o`) browses the server's shared folders, and paths, folders and globs typed into it are searched there. Files
dropped on the page still stay in the browser tab.

It is one static binary with the web viewer built in. It only reads, and it has **no sign-in of its own**: put it
behind your sign-in proxy (Authentik, oauth2-proxy, …).

## Run it

```sh
# the simplest: every file the server's user can read, by its own path (links name /data/…, as you'd type it)
voxbox-server --root /

# or only some folders: by their own paths, or under a name that keeps their real place out of links
voxbox-server --root /data/bids --mount scratch=/scratch/lab --start /data/bids
```

Then open <http://127.0.0.1:8090/> (through your proxy, once it is set up).

| Option | |
|---|---|
| `--root DIR` | share the files under DIR by their own absolute paths. `--root /` shares everything this server's user can read, but the denied folders |
| `--mount NAME=DIR` | share the files under DIR as `/NAME/…` (a mount's name wins over a root's folder of the same name) |
| `--start PATH` | where the file browser starts (default: the first mount, else the first root) |
| `--deny DIR` | never serve what is under DIR. Added to the defaults: `/proc`, `/sys`, `/dev`, `/etc`, `/root`, `/boot`, `/run`, `/var/log`, `/var/lib`, … (`--no-default-deny` drops them) |
| `--allow-hidden` | serve hidden files and folders (`.ssh`, `.env`, …) too: by default they are neither listed nor served |
| `--bind ADDR` | default `127.0.0.1:8090`: only this machine (the proxy) reaches it |
| `--user-header NAME` | the header your proxy sets to the signed-in user (`X-authentik-username`), written to the log with each listing and read |
| `--web-dir DIR` | serve the web viewer from a folder (a `trunk build` of `crates/voxbox-web`) instead of the built-in one |
| `--freesurfer-home DIR` | FreeSurfer's folder (default: `$FREESURFER_HOME`, e.g. `Environment=FREESURFER_HOME=/usr/local/freesurfer` in a systemd unit): label maps with FreeSurfer names (`aseg`, `aparc`, `wmparc`, `synthseg`) opened without `lut=` are coloured and named by its `FreeSurferColorLUT.txt`. The table must be shared (under a `--root` or `--mount`); the log says if it isn't |

Whatever the options, a path is resolved to its real file (symlinks followed) and must still be inside what is
shared: `..` and symlinks can't lead out. What can't be served answers "not found", as if it weren't there.

From the terminal app on the same machine, `Y` copies the same links (without `VOXBOX_SHARE_URL`, it copies the
`voxbox …` command that opens the view instead) (through the terminal, also over ssh: OSC 52;
inside tmux, `set -g set-clipboard on`) and `--link` prints them, given where the server is:

```sh
export VOXBOX_SHARE_URL=https://voxbox.lab.org/
export VOXBOX_SHARE_MOUNTS=scratch=/scratch/lab      # only for --mount: how its names map
voxbox --link --at -42,-20,10 --overlay zstat1.nii.gz:lo=3.1 sub-01_T1w.nii.gz
```

## Access control

The server checks no one: everyone who can reach it can read everything it shares. So:

1. **Keep it on 127.0.0.1** (the default), or on a private interface only the proxy reaches. It warns when it
   listens anywhere else.
2. **Put a sign-in proxy in front of it.** The proxy decides who may open voxbox at all; voxbox doesn't tell users
   apart. Share only what everyone who can sign in may see.
3. **Run it as its own user**, one that can read the imaging data (through a group) and nothing else. `--root /`
   is then "what this user can read", not the whole machine.

Links carry the file in the query (`?open=…`), not after a `#`, because proxies send you to their sign-in page and
back with the path and query: a link opened by someone not signed in yet still lands on its file.

Link previews (the cards Slack and Teams show under a link) are deliberately not supported: their bots can't sign in,
and a preview image would copy the data into their caches. A link shows as a plain link.

### Authentik

With Authentik, make a **Proxy Provider** for voxbox and add it to an outpost. Then either:

- **Forward auth** (your web server checks each request with Authentik, then passes it on to voxbox on
  127.0.0.1): mode *Forward auth (single application)*, external host `https://voxbox.lab.org`. For nginx, a sketch
  of Authentik's documented setup, with voxbox as the upstream:

  ```nginx
  server {
      server_name voxbox.lab.org;
      # listen 443 ssl; certificates …
      client_max_body_size 0;
      proxy_buffering off;            # large files stream through

      location / {
          proxy_pass http://127.0.0.1:8090;
          auth_request /outpost.goauthentik.io/auth/nginx;
          error_page 401 = @goauthentik_proxy_signin;
          auth_request_set $auth_cookie $upstream_http_set_cookie;
          add_header Set-Cookie $auth_cookie;
          auth_request_set $authentik_username $upstream_http_x_authentik_username;
          proxy_set_header X-authentik-username $authentik_username;
      }
      location /outpost.goauthentik.io {
          proxy_pass http://authentik-outpost:9000/outpost.goauthentik.io;   # your outpost
          proxy_set_header Host $host;
          proxy_set_header X-Original-URL $scheme://$http_host$request_uri;
          add_header Set-Cookie $auth_cookie;
          auth_request_set $auth_cookie $upstream_http_set_cookie;
          proxy_pass_request_body off;
          proxy_set_header Content-Length "";
      }
      location @goauthentik_proxy_signin {
          internal;
          add_header Set-Cookie $auth_cookie;
          return 302 /outpost.goauthentik.io/start?rd=$scheme://$http_host$request_uri;   # back to the link
      }
  }
  ```

  and run `voxbox-server --root /data --user-header X-authentik-username`.

- **Proxy** mode (the outpost itself proxies to voxbox): internal host `http://<voxbox host>:8090`. voxbox must then
  listen where the outpost reaches it (`--bind 10.0.0.5:8090`, or the container network), and nothing else may reach
  that address. The outpost sends `X-authentik-username` itself.

Check Authentik's own documentation for your version; the point for voxbox is that the sign-in redirect keeps
`$request_uri` (path and query).

When a sign-in expires while the page is open, voxbox says "signed out? reload the page" instead of showing the
proxy's login page as an image.

## Files at URLs

Links can also name files at `https://` (or `http://`) URLs: `?open=https://host/data/sub-01_bold.nii.gz`. The
browser downloads them itself, so the other server must allow it (CORS: `Access-Control-Allow-Origin`). The
`.json`, `.bval` and `.bvec` beside such a file are found when they are there, but there is no folder listing, so no
BIDS sidecar inheritance and no browsing. These links work on any copy of the web viewer, also without a server
(<https://dheshanm.github.io/voxbox/?open=https://…>).

S3 buckets are planned (as another kind of mount here, so private buckets work through the server's credentials).

## API

The web viewer uses these; all are `GET` and read-only.

| Path | |
|---|---|
| `/api/v1/info` | `{version, mounts, roots, start}`: the page asks it to know a server is there |
| `/api/v1/list?path=P&ancestors=N&recursive=1` | `{file, dirs: [{path, entries: [{name, dir, size}], series?}], truncated}`: the folder at `P` (or holding the file at `P`), `N` folders above it (default 6: voxbox looks that far for a dataset's sidecars), and with `recursive` all below it (up to 100 000 entries). The folder at `P` also has `series: [{number, description, files}]` if it holds DICOM files, so the viewer lists a row per series and opens one by its files |
| `/api/v1/raw?path=P` | the file's bytes as stored: `.gz` stays compressed (the viewer decompresses it), with `Range` and `ETag` |
| `/api/v1/series?path=P` | `{files}`: the files of the DICOM series `P` belongs to, among those in its folder (just `P` if it isn't DICOM), so the viewer fetches only those |
| anything else | the web viewer |

## Build it

Most people don't need to: the release has static Linux binaries (`voxbox-server-x86_64-unknown-linux-musl`,
`…-aarch64-…`). From source, one script builds the web viewer and then the server with it built in, the way the
release does:

```sh
rustup target add wasm32-unknown-unknown   # once
brew install trunk                         # once (or: cargo install trunk --locked)

scripts/build-server.sh                                      # target/release/voxbox-server
scripts/build-server.sh --target x86_64-unknown-linux-musl   # a static Linux binary, from any host
```

Its arguments go to `cargo build` (`--target` may be given more than once). By hand, it is:

```sh
(cd crates/voxbox-web && trunk build --release --public-url ./)
cargo build --release -p voxbox-server --features embed-web
```

`--public-url ./` gives the viewer relative asset paths, so the server also works behind a proxy that puts it under a
subpath; a plain `trunk build` does not. `cargo build -p voxbox-server --features embed-web` alone builds in whatever
is in `crates/voxbox-web/dist`, however old.

Without `--features embed-web` the binary has no viewer and needs `--web-dir crates/voxbox-web/dist`, which is handy
while working on the viewer: rebuild with trunk, reload the page.
