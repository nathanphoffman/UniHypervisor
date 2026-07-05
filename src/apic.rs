// Local APIC access for bringing up the one AP core we support today, via
// the classic INIT-SIPI-SIPI sequence (Intel SDM Vol. 3A, 9.4.4). We don't
// parse ACPI's MADT for v1 -- the AP's APIC ID and the trampoline's fixed
// physical address are both hardcoded, matching the fixed `-smp 2` QEMU
// invocation this project targets.

const LOCAL_APIC_BASE: u32 = 0xFEE0_0000;
const ICR_LOW: u32 = 0x300;
const ICR_HIGH: u32 = 0x310;

const ICR_DELIVERY_STATUS_PENDING: u32 = 1 << 12;

const INIT_ASSERT: u32 = 0x0000_4500;
const SIPI: u32 = 0x0000_4600;

pub const AP_APIC_ID: u32 = 1;
pub const TRAMPOLINE_BASE: u32 = 0x8000;

unsafe fn write_reg(offset: u32, value: u32) {
    unsafe {
        ((LOCAL_APIC_BASE + offset) as *mut u32).write_volatile(value);
    }
}

unsafe fn read_reg(offset: u32) -> u32 {
    unsafe { ((LOCAL_APIC_BASE + offset) as *const u32).read_volatile() }
}

unsafe fn wait_for_send_idle() {
    unsafe {
        while read_reg(ICR_LOW) & ICR_DELIVERY_STATUS_PENDING != 0 {
            core::hint::spin_loop();
        }
    }
}

fn spin_delay(iterations: u32) {
    for _ in 0..iterations {
        core::hint::spin_loop();
    }
}

/// Sends INIT-SIPI-SIPI to `apic_id`, pointing it at code starting at
/// `TRAMPOLINE_BASE`. The delays below are not calibrated against a timer
/// (we don't have one wired up yet) -- they're generous busy-loop spins
/// that are comfortably long under QEMU.
pub unsafe fn start_ap(apic_id: u32) {
    let sipi_vector = TRAMPOLINE_BASE >> 12;

    unsafe {
        write_reg(ICR_HIGH, apic_id << 24);
        write_reg(ICR_LOW, INIT_ASSERT);
        wait_for_send_idle();
    }
    spin_delay(2_000_000);

    for _ in 0..2 {
        unsafe {
            write_reg(ICR_HIGH, apic_id << 24);
            write_reg(ICR_LOW, SIPI | sipi_vector);
            wait_for_send_idle();
        }
        spin_delay(200_000);
    }
}
