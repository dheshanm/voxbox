#!/usr/bin/env bash
# demo-data.sh [DIR]: fetch one subject of AOMIC-PIOP1 (OpenNeuro ds002785, CC0) for the README's images.
#   Snoek et al. (2021), The Amsterdam Open MRI Collection, Sci Data 8:85. doi:10.1038/s41597-021-00870-6
#   Dataset: doi:10.18112/openneuro.ds002785.v2.0.0
# About 75 MB, into DIR (default scratch/aomic) in its BIDS layout, so sidecars (and inherited ones) are found.
# Also FreeSurfer's colour table, for the segmentation's label names. Files already there are skipped.
# scripts/demo.sh renders the images from them.
set -euo pipefail
dir=${1:-scratch/aomic}
base=https://s3.amazonaws.com/openneuro.org/ds002785
files=(
  dataset_description.json
  task-workingmemory_acq-seq_bold.json
  sub-0001/anat/sub-0001_T1w.nii.gz
  sub-0001/anat/sub-0001_T1w.json
  sub-0001/func/sub-0001_task-workingmemory_acq-seq_bold.nii.gz
  sub-0001/func/sub-0001_task-workingmemory_acq-seq_bold.json
  sub-0001/dwi/sub-0001_dwi.nii.gz
  sub-0001/dwi/sub-0001_dwi.bval
  sub-0001/dwi/sub-0001_dwi.bvec
  sub-0001/dwi/sub-0001_dwi.json
  derivatives/freesurfer/sub-0001/mri/aparc+aseg.mgz
)
# fetch URL OUT: download unless OUT is already there
fetch() {
  [[ -s $2 ]] && return
  mkdir -p "$(dirname "$2")"
  echo "fetching ${2#"$dir"/}"
  curl -fsSL --retry 3 -o "$2.part" "$1"
  mv "$2.part" "$2"
}
for f in "${files[@]}"; do
  fetch "$base/${f//+/%2B}" "$dir/$f" # S3 reads a bare + as a space
done
fetch https://raw.githubusercontent.com/freesurfer/freesurfer/dev/distribution/FreeSurferColorLUT.txt \
  "$dir/FreeSurferColorLUT.txt"
echo "$dir"
