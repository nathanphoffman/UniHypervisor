#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"

./build.sh
(cd examples/hello-earth && ./build.sh)
(cd examples/hello-pluto && ./build.sh)

qemu-system-i386 -kernel hypervisor.elf -m 128M -smp 2 \
    -initrd examples/hello-earth/kernel.elf,examples/hello-pluto/kernel.elf \
    -serial stdio
