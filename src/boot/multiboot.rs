// Minimal Multiboot1 info-struct reader. We only care about the module list
// (flags bit 3 / mods_count / mods_addr) -- see the Multiboot Specification,
// section 3.3, for the full struct layout.

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ModuleEntry {
    pub mod_start: u32,
    pub mod_end: u32,
    pub string: u32,
    pub reserved: u32,
}

pub struct Modules {
    addr: u32,
    count: u32,
}

impl Modules {
    pub fn len(&self) -> usize {
        self.count as usize
    }

    pub fn get(&self, index: usize) -> ModuleEntry {
        assert!(index < self.len());
        unsafe { *(self.addr as *const ModuleEntry).add(index) }
    }
}

const FLAG_MEMINFO: u32 = 1 << 1;
const FLAG_MODS: u32 = 1 << 3;

/// Total contiguous RAM starting at physical 0, computed from the
/// Multiboot `mem_upper` field (KB of contiguous memory above 1MB, up to
/// the first memory hole) -- all we need for our flat physical-address
/// partitioning.
///
/// Safety: same as `modules`.
pub unsafe fn total_ram_bytes(info: *const u32) -> Option<u64> {
    let flags = unsafe { info.read_unaligned() };
    if flags & FLAG_MEMINFO == 0 {
        return None;
    }
    let mem_upper_kb = unsafe { info.add(2).read_unaligned() } as u64;
    Some(1024 * 1024 + mem_upper_kb * 1024)
}

/// Safety: `info` must be the multiboot info pointer handed to us by the
/// bootloader in EBX, still valid (i.e. within RAM QEMU/GRUB set up).
pub unsafe fn modules(info: *const u32) -> Option<Modules> {
    let flags = unsafe { info.read_unaligned() };
    if flags & FLAG_MODS == 0 {
        return None;
    }
    let mods_count = unsafe { info.add(5).read_unaligned() };
    let mods_addr = unsafe { info.add(6).read_unaligned() };
    Some(Modules {
        addr: mods_addr,
        count: mods_count,
    })
}
