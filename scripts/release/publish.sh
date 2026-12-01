#!/usr/bin/env bash
# Publishes a Dollyscope release to the public site repo's GitHub Releases (pre-release by default).
#
#   scripts/release/publish.sh <version> [--dir <folder with packages>] [--run <CI run id>] [--final] [--dry-run]
#
# 1. Collects the packages: from --dir, or downloads the installer artifacts of a CI run (--run, or
#    the latest successful CI run for tag v<version>).
# 2. Writes and signs latest.json (scripts/release/manifest.mjs) and refreshes the site's download
#    data (site/src/data/release.json) - rebuild and publish the site afterwards (scripts/site/publish.sh).
# 3. Creates (or updates) release v<version> on nearbycoder/dollyscope-site with every package, its
#    .sha256, latest.json and latest.json.sig. Pre-release unless --final: keep it a pre-release
#    until the installers are code-signed.
#
# Needs gh signed in with access to the site repo. The update signing key comes from
# $UPDATE_SIGNING_KEY (see RELEASE.md); without it the development key is used, which only builds
# with the development public key trust.
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$root"

version="${1:?version, e.g. 1.0.0-beta.1}"; shift
repo="nearbycoder/dollyscope-site"
dir=""; run=""; final=0; dry=0
while [ $# -gt 0 ]; do
  case "$1" in
    --dir) dir="$2"; shift 2 ;;
    --run) run="$2"; shift 2 ;;
    --final) final=1; shift ;;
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
if [ "$final" = 0 ]; then
  cat >> "$notes" <<'EOF'

**Pre-release.** The installers aren't code-signed yet, so macOS and Windows ask you to confirm the first time you open Dollyscope. The download page explains each step: https://nearbycoder.github.io/dollyscope-site/download/
EOF
fi

node scripts/release/manifest.mjs --version "$version" --dir "$dir" --repo "$repo" --notes-file "$notes" --site-data site/src/data/release.json

files=()
for f in "$dir"/*; do
  case "$f" in
    *.dmg|*.exe|*.zip|*.AppImage|*.deb|*.sha256|*/latest.json|*/latest.json.sig) files+=("$f") ;;
  esac
done
echo "release $tag on $repo:"; printf '  %s\n' "${files[@]##*/}"
if [ "$dry" = 1 ]; then echo "(dry run: nothing published)"; exit 0; fi

prerelease=(--prerelease); [ "$final" = 1 ] && prerelease=()
if gh release view "$tag" --repo "$repo" >/dev/null 2>&1; then
  gh release upload "$tag" --repo "$repo" --clobber "${files[@]}"
  gh release edit "$tag" --repo "$repo" --notes-file "$notes" "${prerelease[@]}"
else
  gh release create "$tag" --repo "$repo" --title "Dollyscope $version" --notes-file "$notes" "${prerelease[@]}" "${files[@]}"
fi
echo "published https://github.com/$repo/releases/tag/$tag"
