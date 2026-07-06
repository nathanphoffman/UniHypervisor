#![no_std]

use core::panic::PanicInfo;

const VGA_BUFFER: *mut u8 = 0xb8000 as *mut u8;
const VGA_COLS: usize = 80;
const VGA_ROWS: usize = 25;
const LIGHT_GREEN_ON_BLACK: u8 = 0x0a;

fn vga_clear() {
    for i in 0..(VGA_COLS * VGA_ROWS) {
        unsafe {
            VGA_BUFFER.add(i * 2).write_volatile(b' ');
            VGA_BUFFER.add(i * 2 + 1).write_volatile(LIGHT_GREEN_ON_BLACK);
        }
    }
}

/// Prints `s` starting at (row, col) and returns the column right after
/// it, so callers can chain fragments on the same line without knowing
/// each other's lengths (there's no `alloc`/`format!` here to build one
/// string first).
fn vga_print_at(row: usize, col: usize, s: &str) -> usize {
    let offset = (row * VGA_COLS + col) * 2;
    for (i, byte) in s.bytes().enumerate() {
        unsafe {
            VGA_BUFFER.add(offset + i * 2).write_volatile(byte);
            VGA_BUFFER
                .add(offset + i * 2 + 1)
                .write_volatile(LIGHT_GREEN_ON_BLACK);
        }
    }
    col + s.len()
}

/// Renders `n` as decimal into `buf` (big enough for any u32) and returns
/// the resulting &str slice -- the no_std equivalent of `n.to_string()`.
fn format_u32(n: u32, buf: &mut [u8; 10]) -> &str {
    if n == 0 {
        buf[0] = b'0';
        return unsafe { core::str::from_utf8_unchecked(&buf[..1]) };
    }
    let mut i = buf.len();
    let mut n = n;
    while n > 0 {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
    }
    unsafe { core::str::from_utf8_unchecked(&buf[i..]) }
}

/// Prints a byte count as whole MB, or whole GB once it's large enough to
/// read better that way (matches how a human would describe it: "256MB",
/// "8GB").
fn vga_print_size(row: usize, col: usize, bytes: u32) -> usize {
    let mut buf = [0u8; 10];
    const MB: u32 = 1024 * 1024;
    const GB: u32 = 1024 * MB;
    if bytes >= GB {
        let col = vga_print_at(row, col, format_u32(bytes / GB, &mut buf));
        vga_print_at(row, col, "GB")
    } else {
        let col = vga_print_at(row, col, format_u32(bytes / MB, &mut buf));
        vga_print_at(row, col, "MB")
    }
}

unsafe fn serial_write_byte(byte: u8) {
    unsafe {
        core::arch::asm!("out dx, al", in("dx") 0x3f8u16, in("al") byte);
    }
}

fn spin_delay(iterations: u32) {
    for _ in 0..iterations {
        core::hint::spin_loop();
    }
}

// -- Hypervisor <-> guest reservation info -----------------------------
//
// The hypervisor writes one of these per slot to a fixed physical
// scratch address inside its own identity-mapped 4M-8M window (already
// mapped into every unikernel's address space so ISRs stay reachable),
// keyed by this core's own local APIC ID. See GUEST_INFO_BASE in the
// hypervisor's src/lib.rs -- these two constants and this struct layout
// must be kept in sync by hand; there's no shared crate enforcing it.

const GUEST_INFO_BASE: u32 = 0x0060_0000;
const LOCAL_APIC_BASE: u32 = 0xFEE0_0000;
const APIC_ID_REG: u32 = 0x20;

#[repr(C)]
#[derive(Clone, Copy)]
struct SlotInfo {
    slot: u32,
    kernel_ram_bytes: u32,
    has_bin: u32,
    bin_ram_bytes: u32,
    bin_apic_id: u32,
}

fn read_own_slot_info() -> SlotInfo {
    unsafe {
        let apic_id = (((LOCAL_APIC_BASE + APIC_ID_REG) as *const u32).read_volatile() >> 24) & 0xFF;
        (GUEST_INFO_BASE as *const SlotInfo).add(apic_id as usize).read_volatile()
    }
}

fn print_reservation(info: &SlotInfo) {
    let mut col = 0;
    col = vga_print_at(0, col, "F");
    {
        let mut buf = [0u8; 10];
        col = vga_print_at(0, col, format_u32(info.slot + 1, &mut buf));
    }
    col = vga_print_at(0, col, " Microkernel: ");
    col = vga_print_size(0, col, info.kernel_ram_bytes);
    col = vga_print_at(0, col, " 1 Core");

    if info.has_bin != 0 {
        col = vga_print_at(0, col, " + ");
        col = vga_print_size(0, col, info.bin_ram_bytes);
        vga_print_at(0, col, " 1 Core reserved for execution");
    } else {
        vga_print_at(0, col, " (no reserved execution core)");
    }
}

#[no_mangle]
pub extern "C" fn kernel_main() -> ! {
    vga_clear();

    let info = read_own_slot_info();
    print_reservation(&info);

    // Heartbeat: proves this core keeps running concurrently with whatever
    // else the hypervisor is hosting, rather than the two just taking turns.
    for _ in 0..20 {
        unsafe {
            serial_write_byte(b'E');
        }
        spin_delay(2_000_000);
    }

    loop {
        unsafe {
            core::arch::asm!("hlt");
        }
    }
}

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    loop {
        unsafe {
            core::arch::asm!("hlt");
        }
    }
}
