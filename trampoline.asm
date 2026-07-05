; Real-mode AP trampoline. The local APIC starts an AP executing here in
; real mode (CS:IP = vector<<8:0000) after a STARTUP IPI, so this has to be
; position-dependent flat machine code -- it is assembled standalone (not
; linked against the hypervisor ELF) and copied verbatim to a fixed
; physical address at runtime; see src/apic.rs.
;
; Two 4-byte "patch slots" sit right after the initial jump, at fixed
; offsets 8 and 12 from the start of this blob. The hypervisor pokes the
; AP's stack-top address and the address of the Rust `ap_entry` function
; into them before sending the SIPI, since this code has no linker to
; resolve those symbols for it.

bits 16
org TRAMPOLINE_BASE

ap_trampoline_start:
    jmp short trampoline_code_start
    nop

align 8
stack_top_slot: dd 0   ; offset 8: AP's stack pointer, filled in by the BSP
entry_ptr_slot: dd 0   ; offset 12: address of `ap_entry`, filled in by the BSP

trampoline_code_start:
    cli
    xor ax, ax
    mov ds, ax
    mov ss, ax

    lgdt [gdt_descriptor]

    mov eax, cr0
    or eax, 1
    mov cr0, eax

    jmp CODE_SEG:protected_entry

gdt_start:
    dq 0x0000000000000000
gdt_code:
    dw 0xFFFF
    dw 0x0000
    db 0x00
    db 10011010b
    db 11001111b
    db 0x00
gdt_data:
    dw 0xFFFF
    dw 0x0000
    db 0x00
    db 10010010b
    db 11001111b
    db 0x00
gdt_end:

gdt_descriptor:
    dw gdt_end - gdt_start - 1
    dd gdt_start

CODE_SEG equ gdt_code - gdt_start
DATA_SEG equ gdt_data - gdt_start

bits 32
protected_entry:
    mov ax, DATA_SEG
    mov ds, ax
    mov es, ax
    mov ss, ax
    mov esp, [stack_top_slot]
    jmp [entry_ptr_slot]
