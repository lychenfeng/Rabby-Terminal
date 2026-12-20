#!/usr/bin/env bash
# Upload package files to the GitLab Generic Package Registry for the current
# tag so that release links stay permanent after job artifacts expire.
#
# No-op outside tag pipelines.
#
# Usage: scripts/ci/upload-assets.sh [dist]
set -euo pipefail

DIST_DIR="${1:-dist}"

if [ -z "${CI_COMMIT_TAG:-}" ]; then
  echo "Not a tag pipeline (CI_COMMIT_TAG is empty); skipping package upload."
  exit 0
fi

: "${CI_API_V4_URL:?CI_API_V4_URL is required}"
: "${CI_PROJECT_ID:?CI_PROJECT_ID is required}"
: "${CI_JOB_TOKEN:?CI_JOB_TOKEN is required}"

UPLOAD_URL="${CI_API_V4_URL}/projects/${CI_PROJECT_ID}/packages/generic/rabby-terminal/${CI_COMMIT_TAG}"

shopt -s nullglob
files=("$DIST_DIR"/*)
if [ "${#files[@]}" -eq 0 ]; then
  echo "No files found in $DIST_DIR" >&2
  exit 1
fi

for file in "${files[@]}"; do
  [ -f "$file" ] || continue
  name="$(basename "$file")"
  target="${UPLOAD_URL}/${name}"
  status="$(curl --silent --output /dev/null --write-out '%{http_code}' \
    --header "JOB-TOKEN: ${CI_JOB_TOKEN}" "$target")"
  if [ "$status" = "200" ]; then
    echo "Already uploaded: $name (skipping)"
    continue
  fi
  echo "Uploading $name -> $target"
  curl --fail --silent --show-error \
    --header "JOB-TOKEN: ${CI_JOB_TOKEN}" \
    --upload-file "$file" \
    "$target"
done