use crate::elf::{Elf32, PT_LOAD};

/// Lowest vaddr among an image's PT_LOAD segments -- the address the
/// unikernel's linker script anchored it at (e.g. 0x100000).
pub fn link_low(image: &Elf32) -> u32 {
    image
        .program_headers()
        .iter()
        .filter(|ph| ph.p_type == PT_LOAD)
        .map(|ph| ph.p_vaddr)
        .min()
        .unwrap_or(0)
}

/// Total size of the vaddr window the image's PT_LOAD segments span,
/// starting at `link_low`.
pub fn span(image: &Elf32, link_low: u32) -> u32 {
    image
        .program_headers()
        .iter()
        .filter(|ph| ph.p_type == PT_LOAD)
        .map(|ph| ph.p_vaddr + ph.p_memsz - link_low)
        .max()
        .unwrap_or(0)
}

/// Copies each PT_LOAD segment of `image` (bytes currently sitting at
/// `module_base`, e.g. a multiboot module) into physical memory starting
/// at `partition_base`, translating each segment's linked vaddr by
/// subtracting `link_low`. Zeroes the bss tail (memsz > filesz).
///
/// Safety: `partition_base` must point to at least `span(image, link_low)`
/// bytes of RAM not otherwise in use, and paging (if enabled on this core)
/// must not yet redirect that destination range.
pub unsafe fn load_into_partition(
    image: &Elf32,
    module_base: *const u8,
    link_low: u32,
    partition_base: u32,
) {
    for ph in image.program_headers() {
        if ph.p_type != PT_LOAD {
            continue;
        }
        unsafe {
            let src = module_base.add(ph.p_offset as usize);
            let dst = (partition_base + (ph.p_vaddr - link_low)) as *mut u8;
            core::ptr::copy_nonoverlapping(src, dst, ph.p_filesz as usize);
            if ph.p_memsz > ph.p_filesz {
                core::ptr::write_bytes(
                    dst.add(ph.p_filesz as usize),
                    0,
                    (ph.p_memsz - ph.p_filesz) as usize,
                );
            }
        }
    }
}
