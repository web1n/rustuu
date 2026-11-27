#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$repo_root"

mode="${1:-dev}"
if [[ "$#" -gt 1 ]]; then
	echo "Usage: $0 [dev|bundle]" >&2
	exit 2
fi

case "$mode" in
	dev)
		cargo build -p rustuu-engine
		exit 0
		;;
	bundle)
		;;
	*)
		echo "Usage: $0 [dev|bundle]" >&2
		exit 2
		;;
esac

target_triple="${TAURI_ENV_TARGET_TRIPLE:-}"
if [[ -z "$target_triple" ]]; then
	echo "TAURI_ENV_TARGET_TRIPLE is required to stage the bundled rustuu-engine" >&2
	exit 1
fi

cargo build --release --target "$target_triple" -p rustuu-engine

target_dir="${CARGO_TARGET_DIR:-target}"
engine_path="$target_dir/$target_triple/release/rustuu-engine"

resource_dir="src-tauri/resources"
mkdir -p "$resource_dir"
install -m 755 "$engine_path" "$resource_dir/rustuu-engine"
