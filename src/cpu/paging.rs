// Minimal non-PAE 32-bit paging setup. We don't need fine-grained
// permissions (no memory protection between cores is an explicit
// non-goal), so most regions are mapped via 4MB "large pages" (PSE) and
// only the low 4MB -- where a unikernel's linked address window lives --
// gets a real 4KB-granularity page table so we can redirect just its
// pages to a different physical partition without disturbing VGA / low
// memory identity mapping in the same 4MB region.

const PAGE_PRESENT: u32 = 1 << 0;
const PAGE_WRITABLE: u32 = 1 << 1;
const PAGE_SIZE_4M: u32 = 1 << 7;

const CR4_PSE: u32 = 1 << 4;
const CR0_PG: u32 = 1 << 31;

// Identity-mapped 4MB window holding the hypervisor's own image (linked at
// 4M, see linker.ld).
const HYPERVISOR_WINDOW_BASE: u32 = 0x0040_0000;

// Identity-mapped 4MB window covering the local APIC's default MMIO base
// (0xFEE00000).
const APIC_WINDOW_BASE: u32 = 0xFEC0_0000;

pub const VGA_ADDR: u32 = 0x000B_8000;
const VGA_PAGE_INDEX: usize = (VGA_ADDR / 4096) as usize;

/// Fixed alias for real VGA physical memory that never gets repointed by
/// the hotkey switch (unlike VGA_ADDR, which is switchable per core).
/// The switch ISR needs a way to reach real VGA regardless of which way
/// the requesting core's *own* 0xB8000 currently points -- without this,
/// reading "what's on screen right now" while switching the BSP itself
/// out would read the BSP's own shadow page instead.
pub const VGA_ALIAS_ADDR: u32 = 0x000B_9000;
const VGA_ALIAS_PAGE_INDEX: usize = (VGA_ALIAS_ADDR / 4096) as usize;

#[repr(align(4096))]
pub struct PageTable([u32; 1024]);

#[repr(align(4096))]
pub struct PageDirectory([u32; 1024]);

impl PageTable {
    const fn new() -> Self {
        PageTable([0; 1024])
    }
}

impl PageDirectory {
    const fn new() -> Self {
        PageDirectory([0; 1024])
    }
}

/// Per-core address space: a page directory plus the one low page table
/// that maps vaddr [0, 4MB).
pub struct AddressSpace {
    directory: PageDirectory,
    low_table: PageTable,
}

impl AddressSpace {
    pub const fn new() -> Self {
        AddressSpace {
            directory: PageDirectory::new(),
            low_table: PageTable::new(),
        }
    }

    /// Builds this core's address space and loads it (but does not enable
    /// paging -- call `enable` once this core is ready to switch over).
    ///
    /// `link_low`/`span` describe the unikernel's linked vaddr window
    /// (e.g. 0x100000, 0x7000); vaddr in that window is redirected to
    /// `partition_base + (vaddr - link_low)`. Everything else in the low
    /// 4MB (low memory) stays identity-mapped, except vaddr 0xB8000 (the
    /// VGA text buffer), which is pointed at `vga_target` -- either real
    /// VGA if this core starts out active, or a private shadow page if
    /// not. The hotkey switch later repoints this per core independently
    /// of whatever the unikernel itself expects, which is what lets two
    /// cores share the one physical VGA buffer without stepping on each
    /// other.
    pub unsafe fn build(&mut self, link_low: u32, span: u32, partition_base: u32, vga_target: u32) {
        for i in 0..1024u32 {
            let vaddr = i * 4096;
            let paddr = if vaddr >= link_low && vaddr < link_low + span {
                partition_base + (vaddr - link_low)
            } else {
                vaddr
            };
            self.low_table.0[i as usize] = (paddr & 0xFFFF_F000) | PAGE_PRESENT | PAGE_WRITABLE;
        }
        self.low_table.0[VGA_PAGE_INDEX] = (vga_target & 0xFFFF_F000) | PAGE_PRESENT | PAGE_WRITABLE;
        self.low_table.0[VGA_ALIAS_PAGE_INDEX] = (VGA_ADDR & 0xFFFF_F000) | PAGE_PRESENT | PAGE_WRITABLE;

        for e in self.directory.0.iter_mut() {
            *e = 0;
        }

        let low_table_addr = &self.low_table as *const PageTable as u32;
        self.directory.0[0] = (low_table_addr & 0xFFFF_F000) | PAGE_PRESENT | PAGE_WRITABLE;

        let hv_pde = (HYPERVISOR_WINDOW_BASE >> 22) as usize;
        self.directory.0[hv_pde] =
            HYPERVISOR_WINDOW_BASE | PAGE_PRESENT | PAGE_WRITABLE | PAGE_SIZE_4M;

        let apic_pde = (APIC_WINDOW_BASE >> 22) as usize;
        self.directory.0[apic_pde] =
            APIC_WINDOW_BASE | PAGE_PRESENT | PAGE_WRITABLE | PAGE_SIZE_4M;
    }

    /// Loads CR3 with this address space and turns on PSE + paging. Only
    /// safe to call once the code currently executing is identity-mapped
    /// by this address space (true for the hypervisor's own 4MB window).
    pub unsafe fn enable(&self) {
        let cr3 = &self.directory as *const PageDirectory as u32;
        unsafe {
            core::arch::asm!(
                "mov {t}, cr4",
                "or {t}, {pse}",
                "mov cr4, {t}",
                "mov cr3, {cr3}",
                "mov {t}, cr0",
                "or {t}, {pg}",
                "mov cr0, {t}",
                t = out(reg) _,
                cr3 = in(reg) cr3,
                pse = const CR4_PSE,
                pg = const CR0_PG,
                options(nostack),
            );
        }
    }

    /// Repoints vaddr 0xB8000 at a different physical page. Callers must
    /// follow up with an `invlpg`/TLB flush on whichever core actually
    /// uses this address space -- writing the table alone doesn't affect
    /// a core's already-cached translation.
    pub unsafe fn set_vga_target(&mut self, phys_addr: u32) {
        self.low_table.0[VGA_PAGE_INDEX] = (phys_addr & 0xFFFF_F000) | PAGE_PRESENT | PAGE_WRITABLE;
    }
}

pub unsafe fn invalidate_vga_page() {
    unsafe {
        core::arch::asm!("invlpg [{0}]", in(reg) VGA_ADDR, options(nostack));
    }
}
