// Remaps the legacy 8259 PICs so IRQ0-15 land on vectors 0x20-0x2F instead
// of their power-on default of 0x08-0x0F, which collides with CPU
// exception vectors. We only actually want IRQ1 (keyboard) -- everything
// else (the timer in particular) gets masked off since we have no handler
// for it and an unhandled IRQ on an empty IDT gate is a triple fault.

use crate::io::outb;

const PIC1_CMD: u16 = 0x20;
const PIC1_DATA: u16 = 0x21;
const PIC2_CMD: u16 = 0xA0;
const PIC2_DATA: u16 = 0xA1;

const ICW1_INIT: u8 = 0x10;
const ICW1_ICW4: u8 = 0x01;
const ICW4_8086: u8 = 0x01;

pub const IRQ1_VECTOR: u8 = 0x21;

unsafe fn io_wait() {
    unsafe {
        outb(0x80, 0);
    }
}

/// Remaps both PICs to vectors 0x20/0x28 and masks every line except IRQ1.
pub unsafe fn remap_and_mask_all_but_keyboard() {
    unsafe {
        outb(PIC1_CMD, ICW1_INIT | ICW1_ICW4);
        io_wait();
        outb(PIC2_CMD, ICW1_INIT | ICW1_ICW4);
        io_wait();

        outb(PIC1_DATA, 0x20); // master: IRQ0-7 -> vectors 0x20-0x27
        io_wait();
        outb(PIC2_DATA, 0x28); // slave: IRQ8-15 -> vectors 0x28-0x2F
        io_wait();

        outb(PIC1_DATA, 0x04); // tell master there's a slave on IRQ2
        io_wait();
        outb(PIC2_DATA, 0x02); // tell slave its cascade identity
        io_wait();

        outb(PIC1_DATA, ICW4_8086);
        io_wait();
        outb(PIC2_DATA, ICW4_8086);
        io_wait();

        outb(PIC1_DATA, 0xFD); // 1111_1101: only IRQ1 unmasked
        outb(PIC2_DATA, 0xFF); // slave fully masked
    }
}

pub unsafe fn send_eoi() {
    unsafe {
        outb(PIC1_CMD, 0x20);
    }
}
