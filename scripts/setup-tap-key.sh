#!/bin/sh
# One-time setup, run by a maintainer: lets the workflow packages.yml
# write to the Homebrew tap. It makes a new SSH key, adds its public half
# to bayshores/homebrew-und as a deploy key with write access, and saves
# its private half as the secret HOMEBREW_TAP_KEY of bayshores/und.
# The key is deleted from this computer at the end and never printed.
set -eu

folder=$(mktemp -d)
trap 'rm -rf "$folder"' EXIT
ssh-keygen -q -t ed25519 -N "" -C "bayshores/und packages workflow" -f "$folder/key"
gh repo deploy-key add "$folder/key.pub" --repo bayshores/homebrew-und --allow-write \
  --title "bayshores/und packages workflow"
gh secret set HOMEBREW_TAP_KEY --repo bayshores/und < "$folder/key"
echo "Done: the deploy key is on bayshores/homebrew-und and the secret is on bayshores/und."
