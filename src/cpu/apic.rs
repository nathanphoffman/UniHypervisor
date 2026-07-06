// Local APIC access for bringing up AP cores via the classic
// INIT-SIPI-SIPI sequence (Intel SDM Vol. 3A, 9.4.4). Which APIC IDs
// exist is discovered at runtime from the MADT (see src/acpi.rs) rather
// than hardcoded, so this just takes whatever `apic_id` it's given.

const LOCAL_APIC_BASE: u32 = 0xFEE0_0000;
const ICR_LOW: u32 = 0x300;
const ICR_HIGH: u32 = 0x310;
const ID_REG: u32 = 0x20;

const EOI_REG: u32 = 0xB0;
const SVR_REG: u32 = 0xF0;
const SVR_APIC_ENABLE: u32 = 1 << 8;

const ICR_DELIVERY_STATUS_PENDING: u32 = 1 << 12;

const INIT_ASSERT: u32 = 0x0000_4500;
const SIPI: u32 = 0x0000_4600;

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

/// Sends a normal fixed-vector IPI to `apic_id` -- used for the flush-VGA
/// signal after the hotkey switch patches that core's page table.
pub unsafe fn send_ipi(apic_id: u32, vector: u8) {
    unsafe {
        write_reg(ICR_HIGH, apic_id << 24);
        write_reg(ICR_LOW, vector as u32);
        wait_for_send_idle();
    }
}

/// Must be called by an ISR before returning, or this core's local APIC
/// won't deliver another interrupt at this (or lower) priority.
pub unsafe fn send_eoi() {
    unsafe {
        write_reg(EOI_REG, 0);
    }
}

/// Makes sure this core's local APIC will actually accept fixed-vector
/// IPIs (INIT/SIPI/NMI bypass this, but ordinary IPIs don't).
pub unsafe fn enable_local_apic() {
    unsafe {
        let svr = read_reg(SVR_REG);
        write_reg(SVR_REG, svr | SVR_APIC_ENABLE);
    }
}

/// Reads the local APIC ID of whichever core calls this -- used to find
/// out which discovered MADT entry is "this core" (the BSP), and safe to
/// call even before `enable_local_apic` (it's a plain MMIO read).
pub unsafe fn read_local_apic_id() -> u32 {
    unsafe { (read_reg(ID_REG) >> 24) & 0xFF }
}
