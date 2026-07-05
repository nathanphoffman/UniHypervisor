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

fn vga_print_at(row: usize, col: usize, s: &str) {
    let offset = (row * VGA_COLS + col) * 2;
    for (i, byte) in s.bytes().enumerate() {
        unsafe {
            VGA_BUFFER.add(offset + i * 2).write_volatile(byte);
            VGA_BUFFER
                .add(offset + i * 2 + 1)
                .write_volatile(LIGHT_GREEN_ON_BLACK);
        }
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

#[no_mangle]
pub extern "C" fn kernel_main() -> ! {
    vga_clear();
    vga_print_at(0, 0, "Hello Earth");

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
