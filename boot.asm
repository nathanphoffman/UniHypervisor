; ============================================================================
; boot.asm -- the very first code that runs, written in x86 assembly.
; ============================================================================
;
; WHAT IS ASSEMBLY, BRIEFLY:
; A CPU only understands raw binary instructions (numbers). Assembly is a
; human-readable text form of those exact instructions -- one line of
; assembly usually becomes one CPU instruction, with no higher-level
; concepts like functions, types, or variables. "nasm" (the assembler we
; run) translates this text file into the actual binary bytes the CPU
; executes.
;
; Everything the CPU does happens through a small number of "registers" --
; tiny storage slots built into the CPU itself (not RAM). The general
; purpose ones used below are EAX, EBX, ECX, EDX, ESP (stack pointer), and
; a handful of "segment registers" (CS, DS, ES, FS, GS, SS) explained
; further down. "E" prefix means 32-bit (EAX = 32 bits); dropping it
; (AX) refers to just the lower 16 bits of the same register.
;
; WHY THIS FILE EXISTS AT ALL:
; Rust's `hv_main` function (in src/lib.rs) can't be the very first thing
; that runs, because the CPU boots up in a raw, primitive state (no stack
; set up, no working memory layout, nothing Rust assumes exists yet). This
; file is hand-written assembly that does the minimum setup necessary --
; a valid stack and a basic memory-segmentation table -- and then calls
; into Rust code. Think of it as the tiny bit of scaffolding that has to
; exist before any higher-level code can run at all.

; "bits 32" tells nasm to encode every instruction below as 32-bit x86
; machine code. QEMU's Multiboot loader already places the CPU in 32-bit
; "protected mode" before handing control to us (explained more below), so
; this matches the CPU's actual state when _start below begins running.
bits 32

; ----------------------------------------------------------------------------
; PART 1: The Multiboot header.
; ----------------------------------------------------------------------------
;
; QEMU's `-kernel` flag (see run.sh) can load a compiled program directly
; and jump into it, without needing a full bootloader like GRUB -- but only
; if that program's file starts with a specific, recognizable marker
; called a "Multiboot header". This is simply a fixed sequence of bytes,
; defined by a public specification, that QEMU's loader scans for near the
; start of the file. Finding it tells QEMU "this file is safe to load and
; run directly, here's how".
;
; "equ" defines a compile-time named constant (like a substitution -- every
; place MAGIC appears below, nasm just substitutes 0x1BADB002 in its place;
; nothing is stored in memory for these).
MBALIGN     equ  1 << 0     ; flag bit: ask the loader to page-align modules
MEMINFO     equ  1 << 1     ; flag bit: ask the loader to hand us a memory map
FLAGS       equ  MBALIGN | MEMINFO   ; combine both flag bits together
MAGIC       equ  0x1BADB002          ; the fixed "this is Multiboot" marker value
CHECKSUM    equ -(MAGIC + FLAGS)     ; must make MAGIC+FLAGS+CHECKSUM sum to 0
                                     ; (this is how the loader double-checks
                                     ; the header wasn't corrupted/fake)

; "section .multiboot" starts a new named region of the output file. Think
; of sections as labeled bins: the linker (ld) later decides where in
; memory each bin ends up, but groups everything within a section
; together. This particular section only needs to exist somewhere near
; the very start of the file for QEMU to find it (see linker.ld).
section .multiboot
align 4          ; pad to a 4-byte boundary -- the spec requires this
    ; "dd" = "define doubleword" = emit these exact 4 bytes (32 bits) of
    ; raw data into the file, literally, right here. This is not an
    ; instruction the CPU executes -- it's just data sitting in the
    ; program, which is exactly what the Multiboot header needs to be.
    dd MAGIC
    dd FLAGS
    dd CHECKSUM

; ----------------------------------------------------------------------------
; PART 2: The GDT (Global Descriptor Table).
; ----------------------------------------------------------------------------
;
; Background you need first: x86 CPUs have a legacy feature called
; "segmentation". Every memory address the CPU touches is actually
; relative to one of the segment registers (CS for code, DS/ES/FS/GS/SS
; for data and stack). Each segment register doesn't hold a raw address --
; it holds an index into a table of "descriptors" that each say "this
; segment starts at address X, is Y bytes long, and has these
; permissions". That table is the GDT.
;
; Modern OSes mostly don't use segmentation for its original purpose --
; instead they set up a "flat" GDT where every segment simply starts at 0
; and covers the entire 4GB address space, which effectively makes
; segmentation a no-op you can ignore afterward. That's exactly what we do
; here: it's boilerplate that has to exist for the CPU to function at all
; in this mode, not something meaningfully used later.
;
; We can't rely on whatever GDT (if any) existed before we got control --
; the Multiboot spec doesn't guarantee one -- so we define our own with
; selector values we know for certain, since the interrupt table Rust sets
; up later (see src/idt.rs) needs to reference a known-good code selector.

; "section .data" is where we put ordinary, initialized data (as opposed
; to code, or the special multiboot section above).
section .data
align 8
gdt_start:
    ; Every GDT's very first entry must be a dummy "null descriptor" --
    ; the CPU requires this as entry 0 and never actually uses it. "dq" =
    ; "define quadword" = emit these exact 8 bytes (64 bits, all zero).
    dq 0x0000000000000000

gdt_code:
    ; This is one GDT "descriptor" entry -- 8 bytes total, describing our
    ; flat code segment. The 8 bytes are split into odd, historically-
    ; arranged pieces, because this format dates back decades:
    dw 0xFFFF        ; segment limit, bits 0-15  (low 16 bits of the size)
    dw 0x0000        ; segment base,  bits 0-15  (low 16 bits of the start address)
    db 0x00          ; segment base,  bits 16-23
    ; The "access byte" below packs several 1-bit/multi-bit fields into a
    ; single byte. Written in binary (the trailing "b" means binary) so
    ; each bit is visible: 1 0011 0 1 0
    ;   bit 7   = 1  -> Present (this descriptor is valid/in use)
    ;   bits 6-5= 00 -> Privilege level 0 (most-privileged / "kernel" ring)
    ;   bit 4   = 1  -> this is a normal code/data segment (not a system one)
    ;   bit 3   = 1  -> executable (this is a *code* segment)
    ;   bit 2   = 0  -> "conforming" flag, off (not relevant at ring 0)
    ;   bit 1   = 1  -> readable (code segments can also be read, not just executed)
    ;   bit 0   = 0  -> "accessed" flag, CPU sets this itself later; starts 0
    db 10011010b
    ; This byte packs two unrelated things together:
    ;   upper 4 bits = 1100 -> flags: G=1 (scale the limit by 4KB, see
    ;                          below), D/B=1 (32-bit segment), L=0 (not
    ;                          64-bit "long mode"), AVL=0 (unused)
    ;   lower 4 bits = 1111 -> segment limit, bits 16-19 (the *high* part
    ;                          of the size, continuing from the `dw 0xFFFF`
    ;                          above)
    ; Put together, the full 20-bit limit is 0xFFFFF. Because G=1, the CPU
    ; multiplies that by 4KB, giving 0xFFFFF * 4096 = 4GB -- i.e. "this
    ; segment covers the entire address space", which combined with base
    ; address 0 (below) is what makes this a "flat" segment.
    db 11001111b
    db 0x00          ; segment base, bits 24-31 (base is 0 overall: a flat segment)

gdt_data:
    ; Same shape as gdt_code above, but for a flat *data* segment instead.
    dw 0xFFFF
    dw 0x0000
    db 0x00
    ; Access byte: 1 0011 0 0 1 0
    ;   bit 7=1 Present, bits 6-5=00 ring 0, bit 4=1 normal segment,
    ;   bit 3=0 -> *not* executable (this is a data segment, not code),
    ;   bit 2=0 "grows up" (normal direction), bit 1=1 writable, bit 0=0 accessed
    db 10010010b
    db 11001111b     ; same flags/limit-high as the code segment above
    db 0x00
gdt_end:

; The CPU doesn't want the GDT's contents directly -- it wants a small
; "descriptor" structure telling it where the table is and how big it is,
; which is what gets loaded into the CPU via the `lgdt` instruction later.
gdt_descriptor:
    dw gdt_end - gdt_start - 1   ; size of the table in bytes, minus 1
    dd gdt_start                 ; the table's address

; A "selector" is the value you actually put into a segment register
; (like CS or DS) to say "use this descriptor". It's simply that
; descriptor's byte-offset within the GDT. Since gdt_code is the 2nd
; entry (8 bytes in, after the null descriptor), CODE_SEG is 8 (0x08);
; DATA_SEG is 16 (0x10), being the 3rd entry.
CODE_SEG equ gdt_code - gdt_start
DATA_SEG equ gdt_data - gdt_start

; ----------------------------------------------------------------------------
; PART 3: The stack.
; ----------------------------------------------------------------------------
;
; The "stack" is just a region of memory the CPU uses automatically for
; things like `call`/`ret` (remembering where to return to) and `push`/
; `pop`. It grows *downward* -- ESP (the stack pointer register) starts at
; the high address and moves toward lower addresses as things are pushed.
; Nothing provides a stack for us automatically at boot, so we have to
; reserve some memory for one ourselves.
;
; "section .bss" is for uninitialized memory -- space we need reserved,
; but with no particular starting content (it'll read as zero). Unlike
; .data above, nothing is actually written into the output file for a
; .bss section; it just tells the loader "set aside this much memory".
section .bss
align 16
stack_bottom:
    resb 16384    ; "reserve bytes": set aside 16384 bytes (16KB) of space.
                  ; This doesn't emit any instructions or data -- it's pure
                  ; reserved room, referenced only by the labels around it.
stack_top:
    ; stack_top is the *high* address end of that space -- since the stack
    ; grows downward, this is where we'll point ESP to start from, so the
    ; entire 16KB is available to grow into before running out.

; ----------------------------------------------------------------------------
; PART 4: The actual code that runs.
; ----------------------------------------------------------------------------
section .text

; "global _start" tells the linker (ld) that other files are allowed to
; reference the `_start` label -- specifically, linker.ld marks it as the
; program's entry point (the very first instruction that runs).
global _start

; "extern hv_main" declares that `hv_main` is defined somewhere else (it's
; the Rust function in src/lib.rs) -- this lets us `call` it below even
; though it isn't defined in this file. The linker resolves the actual
; address later, once it has both this file and the compiled Rust code.
extern hv_main

_start:
    ; Point the stack pointer at the top of the 16KB region we reserved
    ; above. From this point on, `call`, `push`, etc. all work normally.
    mov esp, stack_top

    ; "lgdt" ("load GDT") tells the CPU "here is the descriptor table to
    ; use from now on" -- it loads the address+size structure we built
    ; above (gdt_descriptor) into the CPU's internal GDTR register.
    lgdt [gdt_descriptor]

    ; Loading a new GDT doesn't automatically make the CPU re-read CS (the
    ; code segment register) -- it can keep using whatever selector value
    ; was already sitting in CS from before, which may not even be valid
    ; in our new table. A "far jump" (specifying both a segment selector
    ; and an address, separated by the colon) is the standard trick to
    ; force the CPU to reload CS with a known-good value (our CODE_SEG)
    ; and jump to the given label in the same instruction.
    jmp CODE_SEG:.reload_segments

.reload_segments:
    ; CS is now correctly using our GDT. The other segment registers
    ; (DS/ES/FS/GS/SS) still need to be pointed at our flat data segment
    ; explicitly -- unlike CS, they're loaded with a plain `mov`, no jump
    ; needed. "ax" here is just the lower 16 bits of EAX, used as scratch
    ; space to carry the selector value into each register in turn.
    mov ax, DATA_SEG
    mov ds, ax   ; default data segment
    mov es, ax   ; "extra" data segment (used by some string instructions)
    mov fs, ax   ; general-purpose extra segment
    mov gs, ax   ; general-purpose extra segment
    mov ss, ax   ; stack segment (pairs with ESP)

    ; EBX is a general-purpose register. QEMU's Multiboot loader, by
    ; convention, leaves a pointer to its "multiboot info" structure
    ; (memory map, module list, etc.) sitting in EBX when it hands us
    ; control -- we haven't touched EBX up to this point, so it still
    ; holds that value here.
    ;
    ; `call`s in this 32-bit calling convention pass arguments by pushing
    ; them onto the stack first, in reverse order, right before the
    ; `call`. Here there's only one argument, so we just push EBX --
    ; this becomes the `multiboot_info: *const u32` parameter that
    ; `hv_main` receives on the Rust side.
    push ebx

    ; Transfer control to the Rust entry point. `call` pushes the return
    ; address (the `.hang:` label below) onto the stack first, then jumps
    ; -- but hv_main is declared to never return (`-> !` in Rust), so in
    ; practice we never come back here.
    call hv_main

.hang:
    ; Defensive fallback, in case hv_main ever did return unexpectedly
    ; (it shouldn't): disable interrupts, then halt the CPU. `hlt` stops
    ; the processor from executing anything further until an interrupt
    ; arrives; `cli` ("clear interrupt flag") beforehand means even a
    ; normal interrupt won't wake it, so this effectively parks the CPU
    ; forever. The `jmp .hang` after it exists only because certain rare
    ; events (like an NMI) can still resume execution after `hlt`; if
    ; that happens, we just immediately go back to halting again.
    cli
    hlt
    jmp .hang
