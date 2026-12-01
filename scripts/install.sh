#!/bin/sh
# Installs the `und` program on macOS or Linux.
#
#   curl -fsSL https://raw.githubusercontent.com/bayshores/und/main/scripts/install.sh | sh
#
# It downloads the newest release for this computer, checks the file
# against the release's list of checksums, and puts it at
# ~/.local/bin/und. Nothing else is changed, and no password is asked.
#
# To choose something else, set these before the command:
#   UND_VERSION      a version like 0.1.0 (default: the newest release)
#   UND_INSTALL_DIR  the folder to put `und` in (default: ~/.local/bin)
set -eu

repo="bayshores/und"

case "$(uname -s)-$(uname -m)" in
  Darwin-arm64) target="aarch64-apple-darwin" ;;
  Darwin-x86_64) target="x86_64-apple-darwin" ;;
  Linux-x86_64) target="x86_64-unknown-linux-gnu" ;;
  Linux-aarch64 | Linux-arm64) target="aarch64-unknown-linux-gnu" ;;
  *)
    echo "und: there is no ready-made program for this computer ($(uname -s) $(uname -m))." >&2
    echo "Build it from source instead: https://github.com/$repo#build-it" >&2
    exit 1
    ;;
esac

fetch() {
  curl --fail --silent --show-error --location --proto '=https' --retry 3 "$@"
}

version="${UND_VERSION:-}"
version="${version#v}"
if [ -z "$version" ]; then
  # The newest release, early versions included. GitHub answers with a
  # list; the first "tag_name" in it is the newest.
  version=$(fetch "https://api.github.com/repos/$repo/releases?per_page=1" \
    | sed -n 's/.*"tag_name": *"v\{0,1\}\([^"]*\)".*/\1/p' | head -n 1)
  if [ -z "$version" ]; then
    echo "und: could not find out the newest version. Try again, or set UND_VERSION, for example UND_VERSION=0.1.0." >&2
    exit 1
  fi
fi

folder="${UND_INSTALL_DIR:-$HOME/.local/bin}"
file="und-$target"
base="https://github.com/$repo/releases/download/v$version"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

echo "Downloading und $version for $target..."
if ! fetch --output "$work/$file" "$base/$file"; then
  echo "und: the download of $base/$file failed. Check the version and your internet connection." >&2
  exit 1
fi
fetch --output "$work/SHA256SUMS" "$base/SHA256SUMS"

# The file is only installed if its checksum is the one in the release's
# list. This stops a broken download from ever being run.
expected=$(awk -v file="$file" '$2 == file || $2 == "*" file { print $1 }' "$work/SHA256SUMS")
if command -v sha256sum >/dev/null 2>&1; then
  found=$(sha256sum "$work/$file" | cut -d ' ' -f 1)
else
  found=$(shasum -a 256 "$work/$file" | cut -d ' ' -f 1)
fi
if [ -z "$expected" ] || [ "$found" != "$expected" ]; then
  echo "und: the downloaded file does not match the release's checksum. Nothing was installed." >&2
  exit 1
fi

mkdir -p "$folder"
chmod +x "$work/$file"
mv "$work/$file" "$folder/und"
echo "Installed: $folder/und"

case ":$PATH:" in
  *":$folder:"*)
    echo "Try it: und serve my-project"
    ;;
  *)
    echo "Your terminal does not look for programs in $folder yet."
    echo "Try it now with the full path: $folder/und serve my-project"
    echo "To type just 'und' from now on, add this line to the settings file of your shell (~/.zshrc or ~/.bashrc), then open a new terminal:"
    echo "  export PATH=\"$folder:\$PATH\""
    ;;
esac
