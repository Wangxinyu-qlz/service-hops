#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
# OpenIDEA v0.1.63-nightly.20261224, plugin API 1.26
rev=cd2b4271e8f0aea9689dab402d60ced51c62ea58
digest=8245526723e5ad8c5f60bc4bd21c440c04d9ec48400486b4f313b6f2c7d79541
if [ -f .sdk/revision ] && [ "$(cat .sdk/revision)" = "$rev" ]; then exit 0; fi
mkdir -p .sdk
archive=.sdk/openidea.tar.gz
if [ -z "${OPENIDEA_ARCHIVE:-}" ]; then
  curl -fsSL --retry 3 "https://codeload.github.com/l0ng-ai/openidea/tar.gz/$rev" -o "$archive"
else
  archive=$OPENIDEA_ARCHIVE
fi
printf '%s  %s\n' "$digest" "$archive" | shasum -a 256 -c -
tar -xzf "$archive" -C .sdk --strip-components 1 "openidea-$rev/sdk/rust/openidea-plugin" "openidea-$rev/LICENSE"
echo "$rev" > .sdk/revision
