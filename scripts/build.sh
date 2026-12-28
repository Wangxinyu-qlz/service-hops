#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
scripts/sdk.sh
cargo test --locked
cargo build --release --locked --target wasm32-wasip2
mkdir -p dist release
cp target/wasm32-wasip2/release/openidea_service_hops.wasm dist/plugin.wasm
version=$(awk -F'"' '/^version = /{print $2; exit}' plugin.toml)
package="release/xywang.service-hops-$version.oiplugin"
cli=${OPENIDEA_PLUGIN_CLI:-openidea-plugin}
"$cli" pack . --out "$package"
"$cli" check "$package"
shasum -a 256 "$package"
