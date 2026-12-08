#!/usr/bin/env bash
# build-server.sh [cargo build args...]: build voxbox-server with the web viewer built in, the way the release does.
#   scripts/build-server.sh                                          # target/release/voxbox-server
#   scripts/build-server.sh --target x86_64-unknown-linux-musl       # static Linux binary (see .cargo/config.toml)
# Builds the web viewer (crates/voxbox-web) with trunk and relative asset paths, so the server also works behind a
# proxy that puts it under a subpath, then `cargo build --release -p voxbox-server --features embed-web` with your
# arguments (`--target` may be given more than once; `--locked` is passed to trunk too).
# Needs trunk (brew install trunk, or cargo install trunk --locked) and the wasm32-unknown-unknown target.
set -euo pipefail
cd "$(dirname "$0")/.."

command -v trunk > /dev/null || {
  echo "build-server.sh: trunk not found: brew install trunk (or cargo install trunk --locked)" >&2
  exit 1
}
if command -v rustup > /dev/null && ! rustup target list --installed | grep -qx wasm32-unknown-unknown; then
  echo "build-server.sh: the wasm32 target is missing: rustup target add wasm32-unknown-unknown" >&2
  exit 1
fi

trunk_args=() targets=()
prev=
for a in "$@"; do
  [[ $a == --locked ]] && trunk_args+=(--locked)
  [[ $prev == --target ]] && targets+=("$a")
  [[ $a == --target=* ]] && targets+=("${a#--target=}")
  prev=$a
done

(cd crates/voxbox-web && trunk build --release --public-url ./ ${trunk_args[@]+"${trunk_args[@]}"})
cargo build --release -p voxbox-server --features embed-web "$@"

dir=${CARGO_TARGET_DIR:-target}
if ((${#targets[@]} == 0)); then
  echo "built $dir/release/voxbox-server"
else
  for t in "${targets[@]}"; do echo "built $dir/$t/release/voxbox-server"; done
fi
