#!/bin/sh
# Writes `shop.pb` anew after a change of `shop.proto`. It needs `protoc`, or `grpcio-tools` for
# Python.
set -e
cd "$(dirname "$0")"
if command -v protoc >/dev/null; then set -- protoc; else set -- python3 -m grpc_tools.protoc; fi
"$@" -I. --include_imports --descriptor_set_out=shop.pb shop.proto
