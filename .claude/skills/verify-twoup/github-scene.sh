#!/bin/sh
# Makes a folder for the GitHub stand-in in src/fixtures/github/ with its own inbox.json and
# files.json, and prints the path for TWOUP_GH. Run from the root of the checkout.
# Usage: .claude/skills/verify-twoup/github-scene.sh <folder>
set -eu
scene=${1:?usage: github-scene.sh <folder>}
root=$(cd "$(dirname "$0")/../../.." && pwd)
mkdir -p "$scene"
scene=$(cd "$scene" && pwd)
ln -sf "$root/src/fixtures/github/gh" "$scene/gh"
cp -n "$root/src/fixtures/github/inbox.json" "$root/src/fixtures/github/files.json" "$scene/"
printf '%s/gh\n' "$scene"
