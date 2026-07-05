// Ctrl+F1/Ctrl+F2 hotkey handling and the VGA hand-off between cores.
//
// Both unikernels' page tables map vaddr 0xB8000 (VGA text buffer), but
// only the *active* one points at the real physical VGA page; the other
// points at a private shadow page, so its writes don't clobber what's on
// screen. Switching flips both cores' mappings and flushes the stale TLB
// entry on each -- locally via `invlpg` for the BSP (this ISR always runs
// on the BSP, see pic.rs), and via an IPI for the AP, since a core can't
// invalidate another core's TLB directly.

use crate::apic;
use crate::io::inb;
use crate::paging;
use crate::pic;

const SHADOW_SIZE: usize = 4096;

#[repr(align(4096))]
#[allow(dead_code)]
struct ShadowVga([u8; SHADOW_SIZE]);

static mut SHADOW_VGA_A: ShadowVga = ShadowVga([0; SHADOW_SIZE]);
static mut SHADOW_VGA_B: ShadowVga = ShadowVga([0; SHADOW_SIZE]);

/// IPI vector the AP listens on to know it should flush its stale VGA
/// translation after the BSP repoints it.
pub const FLUSH_VGA_VECTOR: u8 = 0xF0;

const SCAN_LCTRL_MAKE: u8 = 0x1D;
const SCAN_LCTRL_BREAK: u8 = 0x9D;
const SCAN_F1_MAKE: u8 = 0x3B;
const SCAN_F2_MAKE: u8 = 0x3C;
const KBD_DATA_PORT: u16 = 0x60;

static mut CTRL_HELD: bool = false;

/// 0 = BSP's unikernel (Hello Earth) owns the real screen, 1 = AP's
/// (Hello Pluto) does.
static mut ACTIVE_SLOT: u8 = 0;

/// The AP's starting VGA target -- it isn't active by default, so it
/// starts out pointed at its own shadow page instead of real VGA.
pub fn initial_ap_vga_target() -> u32 {
    #[allow(static_mut_refs)]
    unsafe {
        &SHADOW_VGA_B as *const ShadowVga as u32
    }
}

fn switch_to(target: u8) {
    unsafe {
        #[allow(static_mut_refs)]
        let current = ACTIVE_SLOT;
        if current == target {
            return;
        }

        #[allow(static_mut_refs)]
        let shadow_a_addr = &SHADOW_VGA_A as *const ShadowVga as u32;
        #[allow(static_mut_refs)]
        let shadow_b_addr = &SHADOW_VGA_B as *const ShadowVga as u32;
        let outgoing_shadow = if current == 0 { shadow_a_addr } else { shadow_b_addr };
        let incoming_shadow = if target == 0 { shadow_a_addr } else { shadow_b_addr };

        // A unikernel that only draws once (like our examples) won't
        // redraw itself just because we repoint its page table -- the
        // bytes it already wrote are sitting in whichever physical page
        // was real VGA at the time. So preserve on-screen state
        // explicitly: save what's currently visible into the outgoing
        // slot's shadow, then restore the incoming slot's last-known
        // screen from its shadow. VGA_ALIAS_ADDR reaches real VGA
        // physical memory regardless of which way this core's own
        // (switchable) 0xB8000 mapping currently points.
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
        crate::BSP_ADDRESS_SPACE
            .set_vga_target(if target == 0 { paging::VGA_ADDR } else { shadow_a_addr });
        #[allow(static_mut_refs)]
        crate::AP_ADDRESS_SPACE
            .set_vga_target(if target == 1 { paging::VGA_ADDR } else { shadow_b_addr });

        // BSP's own TLB: flush directly. AP's TLB: it's a different core,
        // so an IPI is the only way to make it invalidate its own entry.
        paging::invalidate_vga_page();
        apic::send_ipi(apic::AP_APIC_ID, FLUSH_VGA_VECTOR);

        ACTIVE_SLOT = target;
    }
}

#[no_mangle]
pub extern "C" fn keyboard_isr_rust() {
    let scancode = unsafe { inb(KBD_DATA_PORT) };

    match scancode {
        SCAN_LCTRL_MAKE => unsafe { CTRL_HELD = true },
        SCAN_LCTRL_BREAK => unsafe { CTRL_HELD = false },
        SCAN_F1_MAKE if unsafe { CTRL_HELD } => switch_to(0),
        SCAN_F2_MAKE if unsafe { CTRL_HELD } => switch_to(1),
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
