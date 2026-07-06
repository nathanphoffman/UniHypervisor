#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"

./build.sh
(cd examples/hello-earth && ./build.sh)

# The hypervisor now boots the *same* unikernel image on every core it
# decides to use (see src/topology.rs for how it splits cores/RAM between
# unikernel slots and reserved bin-execution cores) -- one module is all
# it needs. -smp here is the physical core count the allocation math sees.
qemu-system-i386 -kernel hypervisor.elf -m 128M -smp 8 \
    -initrd examples/hello-earth/kernel.elf \
    -serial stdio
