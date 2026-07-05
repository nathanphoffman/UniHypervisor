#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"

./build.sh

qemu-system-i386 -kernel hypervisor.elf -m 128M
