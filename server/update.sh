#!/bin/bash
set -euo pipefail
umask 077
cd -- "$(dirname -- "${BASH_SOURCE[0]}")"
exec "${PYTHON:-/usr/bin/python3}" -B gen-config.py
