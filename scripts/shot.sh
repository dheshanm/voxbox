#!/usr/bin/env bash
# shot.sh OUT.png [peek env...]: render one frame with crates/voxbox/examples/peek.rs and photograph it with headless Chrome.
#   FILE=phantom_t1.nii.gz KEYS="2" scripts/shot.sh /tmp/coronal.png
# With HTML=frame.html it photographs a frame peek has already written (OUTDIR=… in peek; scripts/demo.sh does this).
set -euo pipefail
out=$1
CHROME=${CHROME:-"/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"}
cols=${COLS:-160} rows=${ROWS:-48}
if [[ -n ${HTML:-} ]]; then
  html=$HTML
else
  html=$(mktemp -t voxbox).html
  trap 'rm -f "$html"' EXIT
  FORMAT=html COLS=$cols ROWS=$rows cargo run -q --example peek > "$html"
fi
w=$(awk -v c="$cols" 'BEGIN { printf "%d", c * 7.83 + 20 }')
h=$(awk -v r="$rows" 'BEGIN { printf "%d", r * 15.6 + 20 }')
"$CHROME" --headless=new --disable-gpu --hide-scrollbars --force-device-scale-factor=${SCALE:-1} \
  --window-size="$w,$h" --screenshot="$out" "file://$(cd "$(dirname "$html")" && pwd)/$(basename "$html")" >/dev/null 2>&1
echo "$out"
