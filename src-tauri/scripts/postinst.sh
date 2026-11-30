#!/bin/sh
set -eu

if [ "${1:-}" != "configure" ]; then
	exit 0
fi

engine="/usr/lib/rustuu/rustuu-engine"
if [ ! -x "$engine" ]; then
	echo "rustuu-engine is missing from the Debian package: $engine" >&2
	exit 1
fi

if ! command -v setcap >/dev/null 2>&1; then
	echo "setcap is required to grant rustuu-engine CAP_NET_ADMIN (install libcap2-bin)" >&2
	exit 1
fi

if ! setcap cap_net_admin=ep "$engine"; then
	echo "could not grant CAP_NET_ADMIN to rustuu-engine: $engine" >&2
	exit 1
fi
