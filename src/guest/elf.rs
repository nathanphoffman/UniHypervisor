// Minimal ELF32 reader: just enough to find the entry point and PT_LOAD
// segments of a unikernel image sitting in memory as a multiboot module.

#[repr(C)]
pub struct Elf32Header {
    pub e_ident: [u8; 16],
    pub e_type: u16,
    pub e_machine: u16,
    pub e_version: u32,
    pub e_entry: u32,
    pub e_phoff: u32,
    pub e_shoff: u32,
    pub e_flags: u32,
    pub e_ehsize: u16,
    pub e_phentsize: u16,
    pub e_phnum: u16,
    pub e_shentsize: u16,
    pub e_shnum: u16,
    pub e_shstrndx: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Elf32ProgramHeader {
    pub p_type: u32,
    pub p_offset: u32,
    pub p_vaddr: u32,
    pub p_paddr: u32,
    pub p_filesz: u32,
    pub p_memsz: u32,
    pub p_flags: u32,
    pub p_align: u32,
}

pub const PT_LOAD: u32 = 1;
const ELF_MAGIC: [u8; 4] = [0x7f, b'E', b'L', b'F'];

pub struct Elf32 {
    base: *const u8,
    header: *const Elf32Header,
}

impl Elf32 {
    /// Safety: `base` must point to a valid ELF32 image of at least
    /// `size` bytes.
    pub unsafe fn parse(base: *const u8, size: usize) -> Option<Elf32> {
        if size < core::mem::size_of::<Elf32Header>() {
            return None;
        }
        let header = base as *const Elf32Header;
        let ident = unsafe { (*header).e_ident };
        if ident[0..4] != ELF_MAGIC || ident[4] != 1 {
            // Not ELF, or not ELFCLASS32.
            return None;
        }
        Some(Elf32 { base, header })
    }

    pub fn entry(&self) -> u32 {
        unsafe { (*self.header).e_entry }
    }

    pub fn program_headers(&self) -> &[Elf32ProgramHeader] {
        unsafe {
            let phoff = (*self.header).e_phoff as usize;
            let phnum = (*self.header).e_phnum as usize;
            core::slice::from_raw_parts(
                self.base.add(phoff) as *const Elf32ProgramHeader,
                phnum,
            )
        }
    }
}
