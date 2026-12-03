#!/bin/sh
# One-time setup, run by a maintainer: lets the workflow pin-release.yml
# push to main, which otherwise accepts changes only through a pull
# request. It makes a new SSH key, adds its public half to bayshores/und
# as a deploy key with write access, and saves its private half as the
# secret PIN_RELEASE_KEY of bayshores/und. The ruleset "Protect main" lets
# deploy keys through. The key is deleted from this computer at the end
# and never printed.
set -eu

folder=$(mktemp -d)
trap 'rm -rf "$folder"' EXIT
ssh-keygen -q -t ed25519 -N "" -C "bayshores/und pin-release workflow" -f "$folder/key"
gh repo deploy-key add "$folder/key.pub" --repo bayshores/und --allow-write \
  --title "bayshores/und pin-release workflow"
gh secret set PIN_RELEASE_KEY --repo bayshores/und < "$folder/key"
echo "Done: the deploy key and the secret are on bayshores/und."
