// A single, shared 32-bit protected-mode IDT. Both cores point their own
// IDTR at this same table via `load()` -- the entries don't differ per
// core, so there's no need for two copies.

#[repr(C, packed)]
#[derive(Clone, Copy)]
struct Entry {
    offset_low: u16,
    selector: u16,
    zero: u8,
    type_attr: u8,
    offset_high: u16,
}

impl Entry {
    const fn missing() -> Self {
        Entry {
            offset_low: 0,
            selector: 0,
            zero: 0,
            type_attr: 0,
            offset_high: 0,
        }
    }

    fn gate(handler: u32, selector: u16) -> Self {
        const PRESENT_RING0_INTERRUPT_32: u8 = 0x8E;
        Entry {
            offset_low: (handler & 0xFFFF) as u16,
            selector,
            zero: 0,
            type_attr: PRESENT_RING0_INTERRUPT_32,
            offset_high: (handler >> 16) as u16,
        }
    }
}

#[repr(C, packed)]
struct Descriptor {
    limit: u16,
    base: u32,
}

/// Code selector set up by the hypervisor's own GDT in boot.asm (and, not
/// coincidentally, by every unikernel's own flat GDT too -- see the note
/// in paging.rs about why that doesn't matter once a unikernel reloads
/// its own, structurally identical, GDT).
const CODE_SEG: u16 = 0x08;

#[repr(align(8))]
struct Idt([Entry; 256]);

static mut IDT: Idt = Idt([Entry::missing(); 256]);

/// Safety: `handler` must be the address of a naked asm stub (see
/// isr.asm) that preserves all registers and ends in `iretd`, matching
/// this vector's calling convention (with or without a CPU-pushed error
/// code).
pub unsafe fn set_gate(vector: u8, handler: u32) {
    unsafe {
        #[allow(static_mut_refs)]
        let idt = &mut IDT;
        idt.0[vector as usize] = Entry::gate(handler, CODE_SEG);
    }
}

/// Points this core's IDTR at the shared table. Must be called on every
/// core that wants to take interrupts (IDTR is per-core state).
pub unsafe fn load() {
    unsafe {
        #[allow(static_mut_refs)]
        let idt = &IDT;
        let descriptor = Descriptor {
            limit: (core::mem::size_of::<[Entry; 256]>() - 1) as u16,
            base: idt as *const Idt as u32,
        };
        core::arch::asm!("lidt [{0}]", in(reg) &descriptor, options(nostack));
    }
}
