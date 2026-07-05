#![no_std]

mod apic;
mod elf;
mod hotkey;
mod idt;
mod io;
mod loader;
mod multiboot;
mod paging;
mod pic;
pub(crate) mod serial;

use core::fmt::Write;
use core::panic::PanicInfo;
use serial::SerialPort;

/// Physical base of the partition backing the BSP's unikernel (Hello
/// Earth). Chosen to equal the unikernel's own linked address (0x100000)
/// so its window needs no translation on this core -- the hypervisor
/// itself was relinked to 4M (see linker.ld) to free this range up.
const PARTITION_A_BASE: u32 = 0x0010_0000;

/// Physical base of the partition backing the AP's unikernel (Hello
/// Pluto). Sits right after the hypervisor's own 4M-8M identity window.
const PARTITION_B_BASE: u32 = 0x0080_0000;

pub(crate) static mut BSP_ADDRESS_SPACE: paging::AddressSpace = paging::AddressSpace::new();
pub(crate) static mut AP_ADDRESS_SPACE: paging::AddressSpace = paging::AddressSpace::new();

/// The module the AP should boot, stashed here by the BSP before it sends
/// the SIPI -- the AP has no other way to learn where its unikernel lives,
/// since a STARTUP IPI only hands it a CS:IP, no arguments.
static mut MODULE_B: Option<multiboot::ModuleEntry> = None;

#[repr(align(16))]
struct ApStack([u8; 16384]);
static mut AP_STACK: ApStack = ApStack([0; 16384]);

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
/// there, then jumps to its entry point. Shared by both the BSP and AP
/// paths -- same sequence, different module/partition/address space.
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

#[no_mangle]
pub extern "C" fn ap_entry() -> ! {
    let mut serial = SerialPort;
    writeln!(serial, "AP: alive").ok();

    #[allow(static_mut_refs)]
    let module_b = unsafe { MODULE_B }.unwrap_or_else(|| {
        writeln!(serial, "AP: no module assigned").ok();
        halt();
    });

    unsafe {
        #[allow(static_mut_refs)]
        let address_space = &mut AP_ADDRESS_SPACE;
        boot_unikernel_from_module(
            module_b,
            PARTITION_B_BASE,
            hotkey::initial_ap_vga_target(),
            address_space,
            &mut serial,
            "AP",
        )
    }
}

#[no_mangle]
pub extern "C" fn hv_main(multiboot_info: *const u32) -> ! {
    vga_clear();
    vga_print_at(0, 0, "UniHypervisor: stage 1 (bringing up unikernels)");

    let mut serial = SerialPort;
    writeln!(serial, "UniHypervisor: stage 1 alive").ok();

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

    unsafe {
        idt::set_gate(pic::IRQ1_VECTOR, keyboard_isr_stub as *const () as usize as u32);
        idt::set_gate(hotkey::FLUSH_VGA_VECTOR, flush_vga_isr_stub as *const () as usize as u32);
        idt::set_gate(8, exc_df_stub as *const () as usize as u32);
        idt::set_gate(13, exc_gp_stub as *const () as usize as u32);
        idt::set_gate(14, exc_pf_stub as *const () as usize as u32);
        pic::remap_and_mask_all_but_keyboard();
    }

    if mods.len() >= 2 {
        let module_b = mods.get(1);
        writeln!(
            serial,
            "module 1 (AP unikernel): [{:#010x}..{:#010x})",
            module_b.mod_start, module_b.mod_end
        )
        .ok();
        unsafe {
            MODULE_B = Some(module_b);
        }

        unsafe {
            core::ptr::copy_nonoverlapping(
                TRAMPOLINE.as_ptr(),
                apic::TRAMPOLINE_BASE as *mut u8,
                TRAMPOLINE.len(),
            );

            #[allow(static_mut_refs)]
            let stack_top = AP_STACK.0.as_ptr().add(AP_STACK.0.len()) as u32;
            let entry_ptr = ap_entry as *const () as usize as u32;

            ((apic::TRAMPOLINE_BASE + 8) as *mut u32).write_volatile(stack_top);
            ((apic::TRAMPOLINE_BASE + 12) as *mut u32).write_volatile(entry_ptr);

            writeln!(serial, "starting AP (apic id {})...", apic::AP_APIC_ID).ok();
            apic::start_ap(apic::AP_APIC_ID);
        }
    } else {
        writeln!(serial, "only 1 module found, running single-core").ok();
    }

    let module_a = mods.get(0);
    writeln!(
        serial,
        "module 0 (BSP unikernel): [{:#010x}..{:#010x})",
        module_a.mod_start, module_a.mod_end
    )
    .ok();

    unsafe {
        #[allow(static_mut_refs)]
        let address_space = &mut BSP_ADDRESS_SPACE;
        boot_unikernel_from_module(
            module_a,
            PARTITION_A_BASE,
            paging::VGA_ADDR,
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
