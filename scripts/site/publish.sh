#!/usr/bin/env bash
# Builds the marketing site and pushes it to the public nearbycoder/dollyscope-site repo, whose
# Pages workflow deploys it to https://nearbycoder.github.io/dollyscope-site/.
#
#   scripts/site/publish.sh [--message "commit message"] [--dry-run]
#
# Set PUBLIC_API_BASE to the deployed checkout service to turn the buy page's checkout on; without
# it the buy page says checkout opens at launch.
set -euo pipefail
root="$(cd "$(dirname "$0")/../.." && pwd)"
repo="nearbycoder/dollyscope-site"
message="Publish site"; dry=0
while [ $# -gt 0 ]; do
  case "$1" in
    --message) message="$2"; shift 2 ;;
    --dry-run) dry=1; shift ;;
    *) echo "unknown option $1" >&2; exit 2 ;;
  esac
done

(cd "$root/site" && npm ci --no-audit --no-fund && npm run build)

work="$root/target/site-repo"
if [ ! -d "$work/.git" ]; then
  rm -rf "$work"
  gh repo clone "$repo" "$work" -- --depth 1 2>/dev/null || { mkdir -p "$work"; git -C "$work" init -q -b main; git -C "$work" remote add origin "git@github.com:$repo.git"; }
fi
git -C "$work" fetch -q origin main 2>/dev/null && git -C "$work" reset -q --hard origin/main || true

rm -rf "$work/public"
cp -R "$root/site/dist" "$work/public"
touch "$work/public/.nojekyll"
mkdir -p "$work/.github/workflows"
cp "$root/packaging/site-repo/pages.yml" "$work/.github/workflows/pages.yml"
cp "$root/packaging/site-repo/README.md" "$work/README.md"

git -C "$work" add -A
if git -C "$work" diff --cached --quiet; then echo "site unchanged"; exit 0; fi
git -C "$work" -c user.name="$(git -C "$root" config user.name)" -c user.email="$(git -C "$root" config user.email)" commit -q -m "$message"
if [ "$dry" = 1 ]; then echo "(dry run: committed in $work, not pushed)"; exit 0; fi
git -C "$work" push -q origin HEAD:main
echo "pushed; Pages deploys https://nearbycoder.github.io/dollyscope-site/"
