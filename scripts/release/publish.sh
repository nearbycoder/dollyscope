#!/usr/bin/env bash
# Publishes a Dollyscope release to nearbycoder/dollyscope GitHub Releases and updates the legacy
# update manifest on nearbycoder/dollyscope-site (v1.0.0-beta.1) so older betas discover the new
# release automatically.
#
#   scripts/release/publish.sh <version> [--dir <folder with packages>] [--run <CI run id>] [--prerelease] [--dry-run]
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$root"

version="${1:?version, e.g. 1.0.0}"; shift
repo="nearbycoder/dollyscope"
beta_repo="nearbycoder/dollyscope-site"
beta_tag="v1.0.0-beta.1"
dir=""; run=""; pre=0; dry=0
while [ $# -gt 0 ]; do
  case "$1" in
    --dir) dir="$2"; shift 2 ;;
    --run) run="$2"; shift 2 ;;
    --prerelease) pre=1; shift ;;
    --dry-run) dry=1; shift ;;
    *) echo "unknown option $1" >&2; exit 2 ;;
  esac
done
tag="v$version"

if [ -z "$dir" ]; then
  dir="$root/target/release-$version"
  rm -rf "$dir" && mkdir -p "$dir"
  if [ -z "$run" ]; then
    run="$(gh run list --workflow ci.yml --branch "$tag" --status success --limit 1 --json databaseId --jq '.[0].databaseId')"
    [ -n "$run" ] || { echo "no successful CI run for $tag; pass --run or --dir" >&2; exit 1; }
  fi
  gh run download "$run" --dir "$dir/artifacts" --pattern 'dollyscope-*'
  find "$dir/artifacts" -type f \( -name '*.dmg' -o -name '*.exe' -o -name '*.zip' -o -name '*.AppImage' -o -name '*.deb' -o -name '*.sha256' \) -exec mv {} "$dir/" \;
  rm -rf "$dir/artifacts"
fi
dir="$(cd "$dir" && pwd)"

# Release notes: this version's section of CHANGELOG.md.
notes="$dir/notes.md"
awk -v v="$version" '
  $0 ~ "^## " { if (found) exit; if (index($0, v) > 0) { found = 1; next } }
  found { print }
' CHANGELOG.md > "$notes"
[ -s "$notes" ] || echo "Dollyscope $version" > "$notes"
cat >> "$notes" <<'EOF'

> **First launch (unsigned builds):** macOS and Windows are not code-signed yet, so the OS asks you to confirm on first launch. See the [download page](https://nearbycoder.github.io/dollyscope-site/download/) or [README](https://github.com/nearbycoder/dollyscope#getting-started) for step-by-step instructions.
EOF

node scripts/release/manifest.mjs --version "$version" --dir "$dir" --repo "$repo" --notes-file "$notes" --site-data site/src/data/release.json

files=()
for f in "$dir"/*; do
  case "$f" in
    *.dmg|*.exe|*.zip|*.AppImage|*.deb|*.sha256|*/SHA256SUMS.txt|*/latest.json|*/latest.json.sig) files+=("$f") ;;
  esac
done
echo "release $tag on $repo:"; printf '  %s\n' "${files[@]##*/}"
if [ "$dry" = 1 ]; then echo "(dry run: nothing published)"; exit 0; fi

flags=()
[ "$pre" = 1 ] && flags+=(--prerelease)
if gh release view "$tag" --repo "$repo" >/dev/null 2>&1; then
  gh release upload "$tag" --repo "$repo" --clobber "${files[@]}"
  gh release edit "$tag" --repo "$repo" --notes-file "$notes" "${flags[@]}"
else
  gh release create "$tag" --repo "$repo" --title "Dollyscope $version" --notes-file "$notes" "${flags[@]}" "${files[@]}"
fi
echo "published https://github.com/$repo/releases/tag/$tag"

# Keep the legacy beta release's signed manifest pointing at the latest stable release so installed
# 1.0.0-beta.1 copies find and verify the upgrade automatically.
if [ "$pre" = 0 ] && gh release view "$beta_tag" --repo "$beta_repo" >/dev/null 2>&1; then
  gh release upload "$beta_tag" --repo "$beta_repo" --clobber "$dir/latest.json" "$dir/latest.json.sig"
  echo "updated legacy update manifest on $beta_repo ($beta_tag)"
fi
