#![no_std]

mod boot;
mod cpu;
mod guest;
mod hotkey;

// Re-exported at the crate root so every existing `crate::apic`,
// `paging::`-style reference throughout the codebase keeps resolving
// unchanged regardless of which subfolder (cpu/boot/guest) a module
// actually lives in.
pub(crate) use boot::{acpi, multiboot, topology};
pub(crate) use cpu::{apic, idt, io, paging, pic, serial};
pub(crate) use guest::{elf, loader};

use core::fmt::Write;
use core::panic::PanicInfo;
use serial::SerialPort;
use topology::{Topology, MAX_CORES};

/// One address space per unikernel slot, indexed the same way as
/// `TOPOLOGY.slots` -- slot 0 is always the BSP.
pub(crate) static mut ADDRESS_SPACES: [paging::AddressSpace; MAX_CORES] = {
    const EMPTY: paging::AddressSpace = paging::AddressSpace::new();
    [EMPTY; MAX_CORES]
};

/// Filled in once, early in `hv_main`, before any AP is started -- read
/// afterward by every core (including APs and the hotkey ISR) as
/// effectively immutable.
pub(crate) static mut TOPOLOGY: Topology = Topology::empty();

/// Fixed physical scratch address inside the hypervisor's own 4M-8M
/// identity-mapped window (comfortably past its own ~350KB image, see
/// paging.rs's HYPERVISOR_WINDOW_BASE) where each unikernel slot's
/// reservation info is written, keyed by APIC ID -- that window is
/// already mapped into every unikernel's address space so a guest can
/// read this directly with no new mapping. Must match GUEST_INFO_BASE in
/// the guest unikernel's own source (e.g.
/// examples/hello-earth/src/lib.rs) -- there's no shared crate between
/// hypervisor and guest to enforce this at compile time.
const GUEST_INFO_BASE: u32 = 0x0060_0000;

/// Layout shared (by convention, not by shared code) with guest
/// unikernels: what a slot is allowed to use beyond its own core and RAM.
#[repr(C)]
#[derive(Clone, Copy)]
struct SlotInfo {
    slot: u32,
    kernel_ram_bytes: u32,
    has_bin: u32,
    bin_ram_bytes: u32,
    bin_apic_id: u32,
}

unsafe fn write_slot_info(apic_id: u32, info: SlotInfo) {
    unsafe {
        (GUEST_INFO_BASE as *mut SlotInfo).add(apic_id as usize).write_volatile(info);
    }
}

/// The single unikernel image every slot boots, stashed here by the BSP
/// so each AP (which has no other way to learn where it lives, since a
/// STARTUP IPI only hands it a CS:IP, no arguments) can find it.
static mut SHARED_MODULE: Option<multiboot::ModuleEntry> = None;

#[repr(align(16))]
struct ApStack([u8; 16384]);

impl ApStack {
    const fn new() -> Self {
        ApStack([0; 16384])
    }
}

/// One stack per non-BSP core we might start: unikernel AP slots first,
/// then reserved bin-execution cores.
const AP_STACK_SLOTS: usize = MAX_CORES - 1;
static mut AP_STACKS: [ApStack; AP_STACK_SLOTS] = {
    const EMPTY: ApStack = ApStack::new();
    [EMPTY; AP_STACK_SLOTS]
};

static TRAMPOLINE: &[u8] = include_bytes!("../trampoline.bin");

const VGA_BUFFER: *mut u8 = 0xb8000 as *mut u8;
const VGA_COLS: usize = 80;
const VGA_ROWS: usize = 25;
const LIGHT_GREY_ON_BLACK: u8 = 0x07;

fn vga_clear() {
    for i in 0..(VGA_COLS * VGA_ROWS) {
        unsafe {
            VGA_BUFFER.add(i * 2).write_volatile(b' ');
            VGA_BUFFER.add(i * 2 + 1).write_volatile(LIGHT_GREY_ON_BLACK);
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
                .write_volatile(LIGHT_GREY_ON_BLACK);
        }
    }
}

/// Copies `module`'s PT_LOAD segments into `partition_base`, builds and
/// enables `address_space` so the unikernel's linked vaddr window resolves
/// there, then jumps to its entry point. Shared by the BSP and every
/// unikernel AP -- same sequence, different partition/address space.
unsafe fn boot_unikernel_from_module(
    module: multiboot::ModuleEntry,
    partition_base: u32,
    vga_target: u32,
    address_space: &mut paging::AddressSpace,
    serial: &mut SerialPort,
    label: &str,
) -> ! {
    let size = module.mod_end - module.mod_start;
    let image = match unsafe { elf::Elf32::parse(module.mod_start as *const u8, size as usize) } {
        Some(image) => image,
        None => {
            writeln!(serial, "{label}: module is not a valid ELF32 image").ok();
            halt();
        }
    };

    let link_low = loader::link_low(&image);
    let span = loader::span(&image, link_low);
    writeln!(
        serial,
        "{label}: link_low={:#010x} span={:#x} entry={:#010x} -> partition_base={:#010x}",
        link_low,
        span,
        image.entry(),
        partition_base
    )
    .ok();

    unsafe {
        loader::load_into_partition(&image, module.mod_start as *const u8, link_low, partition_base);
        address_space.build(link_low, span, partition_base, vga_target);
        address_space.enable();

        // IDTR and the local APIC's software-enable bit are per-core
        // state -- each core has to set these up for itself, even though
        // the IDT contents and PIC setup are shared/global.
        idt::load();
        apic::enable_local_apic();
        core::arch::asm!("sti");
    }

    writeln!(serial, "{label}: paging enabled, interrupts on, jumping to unikernel entry").ok();

    type EntryFn = unsafe extern "C" fn() -> !;
    let entry: EntryFn = unsafe { core::mem::transmute::<usize, EntryFn>(image.entry() as usize) };
    unsafe { entry() }
}

unsafe fn start_ap_with_stack(stack_index: usize, apic_id: u32, serial: &mut SerialPort) {
    unsafe {
        #[allow(static_mut_refs)]
        let stack_top = AP_STACKS[stack_index].0.as_ptr().add(AP_STACKS[stack_index].0.len()) as u32;
        let entry_ptr = ap_entry as *const () as usize as u32;

        ((apic::TRAMPOLINE_BASE + 8) as *mut u32).write_volatile(stack_top);
        ((apic::TRAMPOLINE_BASE + 12) as *mut u32).write_volatile(entry_ptr);

        writeln!(serial, "starting AP (apic id {})...", apic_id).ok();
        apic::start_ap(apic_id);
    }
}

/// Identifies which stack slot this AP is running on by finding which
/// stack's byte range its own current ESP falls in. The trampoline sets
/// ESP to that stack's exact top before jumping to `ap_entry`, but by the
/// time we're in this function, `ap_entry`'s own prologue and the `call`
/// to get here have already pushed a handful of bytes onto it -- a range
/// check tolerates that (and is safe up to the full 16KB stack), where an
/// exact-equality check on ESP is not.
fn own_stack_index() -> Option<usize> {
    let esp: u32;
    unsafe {
        core::arch::asm!("mov {0}, esp", out(reg) esp, options(nomem, nostack));
    }
    for i in 0..AP_STACK_SLOTS {
        #[allow(static_mut_refs)]
        let base = unsafe { AP_STACKS[i].0.as_ptr() as u32 };
        #[allow(static_mut_refs)]
        let top = unsafe { AP_STACKS[i].0.as_ptr().add(AP_STACKS[i].0.len()) as u32 };
        if esp <= top && esp >= base {
            return Some(i);
        }
    }
    None
}

#[no_mangle]
pub extern "C" fn ap_entry() -> ! {
    let mut serial = SerialPort;

    let stack_index = match own_stack_index() {
        Some(i) => i,
        None => {
            writeln!(serial, "AP: couldn't identify own stack, halting").ok();
            halt();
        }
    };

    #[allow(static_mut_refs)]
    let topo = unsafe { &TOPOLOGY };
    let unikernel_aps = topo.slot_count - 1; // BSP already covers slot 0

    if stack_index < unikernel_aps {
        let slot = stack_index + 1;
        writeln!(serial, "AP: alive as F{} (unikernel slot)", slot + 1).ok();

        #[allow(static_mut_refs)]
        let module = unsafe { SHARED_MODULE }.unwrap_or_else(|| {
            writeln!(serial, "AP: no module assigned").ok();
            halt();
        });
        let s = topo.slots[slot];

        unsafe {
            #[allow(static_mut_refs)]
            let address_space = &mut ADDRESS_SPACES[slot];
            boot_unikernel_from_module(
                module,
                s.partition_base,
                hotkey::initial_vga_target(slot),
                address_space,
                &mut serial,
                "AP",
            )
        }
    } else {
        let bin_index = stack_index - unikernel_aps;
        let s = topo.slots[bin_index];
        writeln!(
            serial,
            "AP: alive as reserved bin-execution core for F{} ({}K standing by, apic_id={})",
            bin_index + 1,
            s.bin_ram_bytes / 1024,
            s.bin_apic_id
        )
        .ok();

        unsafe {
            idt::load();
            apic::enable_local_apic();
            core::arch::asm!("sti");
        }
        halt();
    }
}

fn report_topology(serial: &mut SerialPort, topo: &Topology, discovered_count: usize) {
    writeln!(
        serial,
        "topology: {} core(s) discovered, {} unikernel slot(s), {} reserved bin core(s)",
        discovered_count, topo.slot_count, topo.reserved_cores
    )
    .ok();
    for i in 0..topo.slot_count {
        let s = topo.slots[i];
        if s.has_bin {
            writeln!(
                serial,
                "  F{}: apic_id={} partition={:#010x} kernel_ram={}K, reserved bin core apic_id={} bin_ram={}K",
                i + 1,
                s.apic_id,
                s.partition_base,
                s.kernel_ram_bytes / 1024,
                s.bin_apic_id,
                s.bin_ram_bytes / 1024
            )
            .ok();
        } else {
            writeln!(
                serial,
                "  F{}: apic_id={} partition={:#010x} kernel_ram={}K (no reserved bin core -- executing a bin here blocks this slot)",
                i + 1,
                s.apic_id,
                s.partition_base,
                s.kernel_ram_bytes / 1024
            )
            .ok();
        }
    }
}

#[no_mangle]
pub extern "C" fn hv_main(multiboot_info: *const u32) -> ! {
    vga_clear();
    vga_print_at(0, 0, "UniHypervisor: stage 1 (bringing up unikernels)");

    let mut serial = SerialPort;
    writeln!(serial, "UniHypervisor: stage 1 alive").ok();

    unsafe {
        idt::set_gate(pic::IRQ1_VECTOR, keyboard_isr_stub as *const () as usize as u32);
        idt::set_gate(hotkey::FLUSH_VGA_VECTOR, flush_vga_isr_stub as *const () as usize as u32);
        idt::set_gate(8, exc_df_stub as *const () as usize as u32);
        idt::set_gate(13, exc_gp_stub as *const () as usize as u32);
        idt::set_gate(14, exc_pf_stub as *const () as usize as u32);
        pic::remap_and_mask_all_but_keyboard();
    }

    let mods = match unsafe { multiboot::modules(multiboot_info) } {
        None => {
            writeln!(serial, "no multiboot modules found (missing -initrd?)").ok();
            halt();
        }
        Some(mods) if mods.len() < 1 => {
            writeln!(serial, "expected at least 1 multiboot module, found {}", mods.len()).ok();
            halt();
        }
        Some(mods) => mods,
    };
    let module = mods.get(0);
    unsafe {
        SHARED_MODULE = Some(module);
    }
    writeln!(
        serial,
        "shared unikernel module: [{:#010x}..{:#010x})",
        module.mod_start, module.mod_end
    )
    .ok();

    let total_ram_bytes = unsafe { multiboot::total_ram_bytes(multiboot_info) }.unwrap_or(32 * 1024 * 1024);

    let bsp_apic_id = unsafe { apic::read_local_apic_id() };
    let mut discovered = [0u32; MAX_CORES];
    let discovered_count = unsafe { acpi::discover_apic_ids(bsp_apic_id, &mut discovered) };

    unsafe {
        TOPOLOGY = topology::plan(total_ram_bytes, &discovered[..discovered_count]);
    }
    #[allow(static_mut_refs)]
    let topo = unsafe { &TOPOLOGY };

    report_topology(&mut serial, topo, discovered_count);

    if topo.slot_count == 1 && topo.reserved_cores == 0 {
        writeln!(serial, "running single-core (only 1 usable core found)").ok();
    }

    for i in 0..topo.slot_count {
        let s = topo.slots[i];
        unsafe {
            write_slot_info(
                s.apic_id,
                SlotInfo {
                    slot: i as u32,
                    kernel_ram_bytes: s.kernel_ram_bytes,
                    has_bin: s.has_bin as u32,
                    bin_ram_bytes: s.bin_ram_bytes,
                    bin_apic_id: s.bin_apic_id,
                },
            );
        }
    }

    unsafe {
        core::ptr::copy_nonoverlapping(TRAMPOLINE.as_ptr(), apic::TRAMPOLINE_BASE as *mut u8, TRAMPOLINE.len());
    }

    let mut stack_index = 0usize;
    for slot in 1..topo.slot_count {
        unsafe { start_ap_with_stack(stack_index, topo.slots[slot].apic_id, &mut serial) };
        stack_index += 1;
    }
    for bin in 0..topo.reserved_cores {
        unsafe { start_ap_with_stack(stack_index, topo.slots[bin].bin_apic_id, &mut serial) };
        stack_index += 1;
    }

    unsafe {
        #[allow(static_mut_refs)]
        let address_space = &mut ADDRESS_SPACES[0];
        boot_unikernel_from_module(
            module,
            topo.slots[0].partition_base,
            hotkey::initial_vga_target(0),
            address_space,
            &mut serial,
            "BSP",
        )
    }
}

extern "C" {
    fn keyboard_isr_stub();
    fn flush_vga_isr_stub();
    fn exc_df_stub();
    fn exc_gp_stub();
    fn exc_pf_stub();
}

#[no_mangle]
pub extern "C" fn exc_df_rust() {
    let mut serial = SerialPort;
    writeln!(serial, "EXCEPTION: double fault").ok();
    halt();
}

#[no_mangle]
pub extern "C" fn exc_gp_rust() {
    let mut serial = SerialPort;
    writeln!(serial, "EXCEPTION: general protection fault").ok();
    halt();
}

#[no_mangle]
pub extern "C" fn exc_pf_rust() {
    let mut serial = SerialPort;
    writeln!(serial, "EXCEPTION: page fault").ok();
    halt();
}

fn halt() -> ! {
    loop {
        unsafe {
            core::arch::asm!("hlt");
        }
    }
}

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    let mut serial = SerialPort;
    writeln!(serial, "PANIC").ok();
    loop {
        unsafe {
            core::arch::asm!("hlt");
        }
    }
}
