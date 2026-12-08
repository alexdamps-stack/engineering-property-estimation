#!/usr/bin/env bash
set -euo pipefail

here=$(cd -- "$(dirname -- "$0")" && pwd)
root=$(cd -- "$here/../../../.." && pwd)
cd "$root"
version=${1:-0.0.0}
out=${2:-"$root/target/block-flow-ubuntu"}
[[ "$version" =~ ^[0-9]+[.][0-9]+[.][0-9]+$ ]]
name="BlockFlow-$version-ubuntu-x64"
cargo build --profile dist --package block-balance-desktop --locked

mkdir -p "$out"
temp=$(mktemp -d)
trap 'rm -rf -- "$temp"' EXIT
stage="$temp/$name"
install -Dm755 target/dist/block-balance-desktop "$stage/bin/block-balance-desktop"
install -Dm755 "$here/block-flow" "$stage/block-flow"
python3 "$here/../stage.py" "$stage" x86_64-unknown-linux-gnu
tar -czf "$out/$name.tar.gz" -C "$temp" "$name"
