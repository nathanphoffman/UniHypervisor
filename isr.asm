; Interrupt entry stubs. Same trampoline pattern the real unikernels use
; for their own keyboard IRQ (pusha/call/popa/iretd) rather than the
; unstable `extern "x86-interrupt"` ABI: save everything, call a plain
; Rust function, restore, return.
;
; Vectors 8/13/14 (#DF/#GP/#PF) are CPU exceptions that push an error code
; below the standard EIP/CS/EFLAGS frame; it has to be popped before
; `iretd` or the return address ends up wrong. Vectors 0x21 (keyboard) and
; 0xF0 (the flush-VGA IPI) are ordinary interrupts with no error code.

bits 32

section .text

global keyboard_isr_stub
extern keyboard_isr_rust
keyboard_isr_stub:
    pusha
    call keyboard_isr_rust
    popa
    iretd

global flush_vga_isr_stub
extern flush_vga_isr_rust
flush_vga_isr_stub:
    pusha
    call flush_vga_isr_rust
    popa
    iretd

global exc_df_stub
extern exc_df_rust
exc_df_stub:
    pusha
    call exc_df_rust
    popa
    add esp, 4
    iretd

global exc_gp_stub
extern exc_gp_rust
exc_gp_stub:
    pusha
    call exc_gp_rust
    popa
    add esp, 4
    iretd

global exc_pf_stub
extern exc_pf_rust
exc_pf_stub:
    pusha
    call exc_pf_rust
    popa
    add esp, 4
    iretd
