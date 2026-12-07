#!/usr/bin/env bash
# demo.sh [DATA]: render the README's GIF (docs/demo.gif) and stills (docs/*.png) from one AOMIC subject.
#   scripts/demo-data.sh && scripts/demo.sh
# Each scene is one peek run (crates/voxbox/examples/peek.rs) that writes a frame per step, photographed by
# scripts/shot.sh (headless Chrome) and joined by gifski. Needs Chrome and gifski (brew install gifski).
# Steps are `keys@ticks`, separated by `;`: the keys pressed before the frame, and how long it shows (1 tick = 0.1 s).
set -euo pipefail
cd "$(dirname "$0")/.."
data=${1:-scratch/aomic}
sub=$data/sub-0001
work=${WORK:-scratch/demo}
export COLS=${COLS:-160} ROWS=${ROWS:-48}
fps=10

t1=$sub/anat/sub-0001_T1w.nii.gz
bold=$sub/func/sub-0001_task-workingmemory_acq-seq_bold.nii.gz
dwi=$sub/dwi/sub-0001_dwi.nii.gz
labels="--labels $data/derivatives/freesurfer/sub-0001/mri/aparc+aseg.mgz:lut=$data/FreeSurferColorLUT.txt,outline"
# the window for the diffusion-weighted volumes (the b0 saturates); the cursor in the corpus callosum
dwi_args="--window 0,3000 --at vox:55,56,34"
for f in "$t1" "$bold" "$dwi"; do
  [[ -s $f ]] || { echo "missing $f: run scripts/demo-data.sh first" >&2; exit 1; }
done

cargo build -q --release --example peek
peek=target/release/examples/peek
rm -rf "$work"
mkdir -p "$work/gif"
n=0 # frames of the GIF so far

# scene NAME FILE ARGS STEPS: render the steps and append them to the GIF, each repeated for its ticks
scene() {
  local name=$1 file=$2 args=$3 steps=$4 keys="" holds=() s i
  IFS=';' read -ra list <<< "$steps"
  for s in "${list[@]}"; do
    keys+="${s%@*}|"
    holds+=("${s##*@}")
  done
  FORMAT=html GRAPHICS=${GRAPHICS:-1} OUTDIR="$work/$name" FILE=$file ARGS=$args KEYS=${keys%|} "$peek"
  for i in "${!holds[@]}"; do
    local png=$work/$name/$(printf %03d "$i").png
    HTML=${png%.png}.html scripts/shot.sh "$png" >/dev/null
    for ((k = 0; k < holds[i]; k++)); do
      cp "$png" "$work/gif/$(printf %04d "$n").png"
      n=$((n + 1))
    done
  done
  echo "$name: ${#holds[@]} frames"
}

# still NAME FILE ARGS KEYS: one frame, kept as docs/NAME.png
still() {
  scene "still-$1" "$2" "$3" "$4@0"
  cp "$work/still-$1/000.png" "docs/$1.png"
}

# 1. a T1w and its FreeSurfer segmentation, on their own grids: step through slices, move the cursor over labels
scene anat "$t1" "$labels" \
  "@12;Up@2;Up@2;Up@2;Up@2;Up@2;Up@2;Down Down Down Down Down Down@4;l l l l l l@3;l l l l l l@3;k k k k k k@8;L@14;Esc@2"
# 2. zoom into the coronal plane, then a lightbox of the axial slices
scene zoom "$t1" "$labels" "2 z@14;Esc 1 m@16;Esc@1"
# 3. a 4D BOLD run: the time series at the cursor, stepping through the volumes
scene bold "$bold" "--at vox:30,25,20" \
  "@12;Right@2;Right@2;Right@2;Right@2;Right@2;Right@2;Right@2;Right@2;Right@2;Right@2;Right@6"
# 4. diffusion: b-values and the gradient direction of each volume
scene dwi "$dwi" "$dwi_args" "@8;Right@4;Right@4;Right@4;Right@4;Right@4;Right@10"
# 5. the header, and the BIDS sidecar with the fields it inherits
scene meta "$bold" "" "i@14;J@18"

gifski --fps "$fps" --width 1200 --quality 80 -o docs/demo.gif "$work"/gif/*.png
ls -lh docs/demo.gif

# stills for the README's gallery
still screenshot "$t1" "$labels" ""
still zoom "$t1" "$labels" "2 z"
still lightbox "$t1" "" "m"
still timeseries "$bold" "--at vox:30,25,20" ""
still diffusion "$dwi" "$dwi_args --vol 4" ""
still metadata "$bold" "" "J"
GRAPHICS=0 still halfblocks "$t1" "" ""
