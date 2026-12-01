#!/bin/sh
# Writes the Homebrew formula for one release of und to standard output.
#
#   scripts/homebrew-formula.sh 0.1.0 SHA256SUMS > Formula/und.rb
#
# The first value is the version, without "v". The second is the release's
# list of checksums. The formula downloads the ready-made programs of that
# GitHub release, so Homebrew compiles nothing. The workflow
# .github/workflows/packages.yml runs this when a release is published
# and puts the result in the tap, github.com/bayshores/homebrew-und.
set -eu

version="$1"
sums="$2"

sum() {
  checksum=$(awk -v file="$1" '$2 == file || $2 == "*" file { print $1 }' "$sums")
  if [ -z "$checksum" ]; then
    echo "homebrew-formula: $1 is not in $sums" >&2
    exit 1
  fi
  echo "$checksum"
}

mac_arm=$(sum und-aarch64-apple-darwin)
mac_intel=$(sum und-x86_64-apple-darwin)
linux_arm=$(sum und-aarch64-unknown-linux-gnu)
linux_intel=$(sum und-x86_64-unknown-linux-gnu)
base="https://github.com/bayshores/und/releases/download/v$version"

cat <<FORMULA
# Written by scripts/homebrew-formula.sh in github.com/bayshores/und.
# Each release of und replaces this file: do not change it by hand.
class Und < Formula
  desc "Exact map of your codebase, read from the code with tree-sitter"
  homepage "https://github.com/bayshores/und"
  license "AGPL-3.0-only"

  on_macos do
    on_arm do
      url "$base/und-aarch64-apple-darwin"
      sha256 "$mac_arm"
    end
    on_intel do
      url "$base/und-x86_64-apple-darwin"
      sha256 "$mac_intel"
    end
  end

  on_linux do
    on_arm do
      url "$base/und-aarch64-unknown-linux-gnu"
      sha256 "$linux_arm"
    end
    on_intel do
      url "$base/und-x86_64-unknown-linux-gnu"
      sha256 "$linux_intel"
    end
  end

  def install
    bin.install Dir["und-*"].first => "und"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/und --version")
  end
end
FORMULA
