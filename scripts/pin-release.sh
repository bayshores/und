#!/bin/sh
# Writes a release's address and checksums into plugin/bin/und, so that
# the Claude Code plugin downloads exactly that release and nothing else.
#
# Run it after a release is published:
#   scripts/pin-release.sh <owner/repository> <version> [SHA256SUMS file]
# Example:
#   scripts/pin-release.sh someone/und 0.1.0
#
# Without the third argument the SHA256SUMS file is downloaded from the
# release. It also writes the version into plugin/.claude-plugin/plugin.json.
# Afterward, commit both files. The workflow "Pin release" does all of
# this by itself when a release is published.
set -eu

if [ $# -lt 2 ]; then
  echo "usage: scripts/pin-release.sh <owner/repository> <version> [SHA256SUMS file]" >&2
  exit 1
fi
repo=$1
version=${2#v}
launcher="$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)/plugin/bin/und"

sums=$(mktemp)
edited=$(mktemp)
trap 'rm -f "$sums" "$edited"' EXIT
if [ $# -ge 3 ]; then
  cp "$3" "$sums"
else
  curl --fail --silent --show-error --location --proto '=https' \
    --output "$sums" "https://github.com/$repo/releases/download/v$version/SHA256SUMS"
fi

cp "$launcher" "$edited"
# Replace one `NAME="..."` line of the launcher.
set_line() {
  sed "s|^$1=\".*\"\$|$1=\"$2\"|" "$edited" > "$edited.next"
  mv "$edited.next" "$edited"
}

set_line VERSION "$version"
set_line REPO "$repo"
for target in aarch64-apple-darwin x86_64-apple-darwin x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu x86_64-pc-windows-msvc; do
  case $target in
    aarch64-apple-darwin) file="und-cli-mac-apple-silicon"; legacy="und-$target" ;;
    x86_64-apple-darwin) file="und-cli-mac-intel"; legacy="und-$target" ;;
    x86_64-unknown-linux-gnu) file="und-cli-linux-x64"; legacy="und-$target" ;;
    aarch64-unknown-linux-gnu) file="und-cli-linux-arm64"; legacy="und-$target" ;;
    x86_64-pc-windows-msvc) file="und-cli-windows-x64.exe"; legacy="und-$target.exe" ;;
  esac
  sum=$(awk -v file="$file" '$2 == file || $2 == "*" file { print $1; exit }' "$sums")
  if [ -z "$sum" ]; then
    sum=$(awk -v file="$legacy" '$2 == file || $2 == "*" file { print $1; exit }' "$sums")
  fi
  if [ -z "$sum" ]; then
    echo "pin-release: SHA256SUMS has no line for $file" >&2
    exit 1
  fi
  set_line "SUM_$(echo "$target" | tr - _)" "$sum"
done

cat "$edited" > "$launcher"
echo "plugin/bin/und now downloads version $version from $repo."

# Claude Code offers an update of the plugin when this number changes.
manifest="$(dirname -- "$launcher")/../.claude-plugin/plugin.json"
sed "s|^  \"version\": \".*\",\$|  \"version\": \"$version\",|" "$manifest" > "$edited"
cat "$edited" > "$manifest"
echo "plugin/.claude-plugin/plugin.json now says version $version."
