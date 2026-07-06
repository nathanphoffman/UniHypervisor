// Ctrl+F1..F8 hotkey handling and the VGA hand-off between cores.
//
// Every slot's address space maps vaddr 0xB8000 (VGA text buffer), but
// only the *active* slot points at the real physical VGA page; the rest
// point at their own private shadow page, so their writes don't clobber
// what's on screen. Switching flips both the outgoing and incoming
// slot's mappings and flushes the stale TLB entry on each -- locally via
// `invlpg` for slot 0 (the BSP; this ISR always runs there, see pic.rs),
// and via an IPI for any other slot, since a core can't invalidate
// another core's TLB directly.

use crate::apic;
use crate::io::inb;
use crate::paging;
use crate::pic;
use crate::topology::{Topology, MAX_CORES};

const SHADOW_SIZE: usize = 4096;

#[repr(align(4096))]
#[allow(dead_code)]
struct ShadowVga([u8; SHADOW_SIZE]);

impl ShadowVga {
    const fn new() -> Self {
        ShadowVga([0; SHADOW_SIZE])
    }
}

static mut SHADOW_VGA: [ShadowVga; MAX_CORES] = {
    const EMPTY: ShadowVga = ShadowVga::new();
    [EMPTY; MAX_CORES]
};

/// IPI vector a non-BSP slot listens on to know it should flush its stale
/// VGA translation after the BSP repoints it.
pub const FLUSH_VGA_VECTOR: u8 = 0xF0;

const SCAN_LCTRL_MAKE: u8 = 0x1D;
const SCAN_LCTRL_BREAK: u8 = 0x9D;
// F1..F8 make codes, index i corresponds to slot i (Ctrl+F1 = slot 0).
const SCAN_F_KEYS_MAKE: [u8; MAX_CORES] = [0x3B, 0x3C, 0x3D, 0x3E, 0x3F, 0x40, 0x41, 0x42];
const KBD_DATA_PORT: u16 = 0x60;

static mut CTRL_HELD: bool = false;

/// Which slot currently owns the real screen.
static mut ACTIVE_SLOT: usize = 0;

fn shadow_addr(slot: usize) -> u32 {
    unsafe {
        #[allow(static_mut_refs)]
        (&SHADOW_VGA[slot] as *const ShadowVga as u32)
    }
}

/// The VGA target a slot's address space should start with: real VGA for
/// slot 0 (active by default), a private shadow page for everyone else.
pub fn initial_vga_target(slot: usize) -> u32 {
    if slot == 0 {
        paging::VGA_ADDR
    } else {
        shadow_addr(slot)
    }
}

unsafe fn flush_slot(slot: usize, topo: &Topology) {
    if slot == 0 {
        unsafe { paging::invalidate_vga_page() };
    } else {
        unsafe { apic::send_ipi(topo.slots[slot].apic_id, FLUSH_VGA_VECTOR) };
    }
}

fn switch_to(target: usize) {
    unsafe {
        #[allow(static_mut_refs)]
        let topo = &crate::TOPOLOGY;
        if target >= topo.slot_count {
            return;
        }

        #[allow(static_mut_refs)]
        let current = ACTIVE_SLOT;
        if current == target {
            return;
        }

        let outgoing_shadow = shadow_addr(current);
        let incoming_shadow = shadow_addr(target);

        // A unikernel that only draws once won't redraw itself just
        // because we repoint its page table -- the bytes it already
        // wrote are sitting in whichever physical page was real VGA at
        // the time. So preserve on-screen state explicitly: save what's
        // currently visible into the outgoing slot's shadow, then
        // restore the incoming slot's last-known screen from its
        // shadow. VGA_ALIAS_ADDR reaches real VGA physical memory
        // regardless of which way this core's own (switchable) 0xB8000
        // mapping currently points.
        core::ptr::copy_nonoverlapping(
            paging::VGA_ALIAS_ADDR as *const u8,
            outgoing_shadow as *mut u8,
            SHADOW_SIZE,
        );
        core::ptr::copy_nonoverlapping(
            incoming_shadow as *const u8,
            paging::VGA_ALIAS_ADDR as *mut u8,
            SHADOW_SIZE,
        );

        #[allow(static_mut_refs)]
        crate::ADDRESS_SPACES[current].set_vga_target(outgoing_shadow);
        #[allow(static_mut_refs)]
        crate::ADDRESS_SPACES[target].set_vga_target(paging::VGA_ADDR);

        flush_slot(current, topo);
        flush_slot(target, topo);

        ACTIVE_SLOT = target;
    }
}

#[no_mangle]
pub extern "C" fn keyboard_isr_rust() {
    let scancode = unsafe { inb(KBD_DATA_PORT) };

    match scancode {
        SCAN_LCTRL_MAKE => unsafe { CTRL_HELD = true },
        SCAN_LCTRL_BREAK => unsafe { CTRL_HELD = false },
        code if unsafe { CTRL_HELD } => {
            if let Some(slot) = SCAN_F_KEYS_MAKE.iter().position(|&c| c == code) {
                switch_to(slot);
            }
        }
        _ => {}
    }

    unsafe {
        pic::send_eoi();
    }
}

#[no_mangle]
pub extern "C" fn flush_vga_isr_rust() {
    unsafe {
        paging::invalidate_vga_page();
        apic::send_eoi();
    }
}
