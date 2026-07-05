#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"

nasm -f elf32 boot.asm -o boot.o
nasm -f elf32 isr.asm -o isr.o
nasm -f bin -DTRAMPOLINE_BASE=0x8000 trampoline.asm -o trampoline.bin

cargo +nightly build \
    -Z build-std=core,alloc,compiler_builtins \
    -Z build-std-features=compiler-builtins-mem \
    -Z json-target-spec \
    --target i686-hypervisor.json \
    --release

ld -m elf_i386 -T linker.ld -o hypervisor.elf \
    boot.o \
    isr.o \
    target/i686-hypervisor/release/libhypervisor.a

echo "Built hypervisor.elf"
