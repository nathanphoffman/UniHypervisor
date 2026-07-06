// Just enough of ACPI to enumerate every core's local APIC ID via the MADT
// (Multiple APIC Description Table): find the RSDP by scanning the BIOS
// area for its signature, follow it to the RSDT, find the table whose
// signature is "APIC", then walk its Processor Local APIC entries. All of
// this runs before paging is enabled (see hv_main), so physical addresses
// are safe to dereference directly. We don't validate any checksums --
// these are QEMU/SeaBIOS's own tables, not hostile input.
//
// Only the legacy 32-bit RSDT path is handled (not XSDT), matching the
// `-M pc`/SeaBIOS target this project boots under; a firmware that only
// publishes an XSDT (pure UEFI) would fall through to the single-core
// fallback below.

const RSDP_SCAN_START: u32 = 0x000E_0000;
const RSDP_SCAN_END: u32 = 0x000F_FFFF;
const RSDP_SIGNATURE: [u8; 8] = *b"RSD PTR ";

#[repr(C, packed)]
#[allow(dead_code)]
struct RsdpV1 {
    signature: [u8; 8],
    checksum: u8,
    oem_id: [u8; 6],
    revision: u8,
    rsdt_address: u32,
}

#[repr(C, packed)]
#[allow(dead_code)]
struct SdtHeader {
    signature: [u8; 4],
    length: u32,
    revision: u8,
    checksum: u8,
    oem_id: [u8; 6],
    oem_table_id: [u8; 8],
    oem_revision: u32,
    creator_id: u32,
    creator_revision: u32,
}

const MADT_ENTRY_LOCAL_APIC: u8 = 0;
const MADT_LOCAL_APIC_ENABLED: u32 = 1 << 0;

unsafe fn find_rsdp() -> Option<u32> {
    let mut addr = RSDP_SCAN_START;
    while addr < RSDP_SCAN_END {
        let candidate = unsafe { (addr as *const [u8; 8]).read_unaligned() };
        if candidate == RSDP_SIGNATURE {
            return Some(addr);
        }
        addr += 16;
    }
    None
}

unsafe fn signature_at(addr: u32) -> [u8; 4] {
    unsafe { (addr as *const [u8; 4]).read_unaligned() }
}

/// Scans an RSDT (header followed by an array of u32 table pointers) for
/// a table with the given 4-byte signature.
unsafe fn find_table_in_rsdt(rsdt_addr: u32, signature: [u8; 4]) -> Option<u32> {
    let header = unsafe { (rsdt_addr as *const SdtHeader).read_unaligned() };
    let header_size = core::mem::size_of::<SdtHeader>();
    if (header.length as usize) < header_size {
        return None;
    }
    let entry_count = (header.length as usize - header_size) / 4;
    let entries = (rsdt_addr as usize + header_size) as *const u32;
    for i in 0..entry_count {
        let table_addr = unsafe { entries.add(i).read_unaligned() };
        if unsafe { signature_at(table_addr) } == signature {
            return Some(table_addr);
        }
    }
    None
}

unsafe fn discover_apic_ids_inner(out: &mut [u32]) -> usize {
    let rsdp_addr = match unsafe { find_rsdp() } {
        Some(addr) => addr,
        None => return 0,
    };
    let rsdp = unsafe { (rsdp_addr as *const RsdpV1).read_unaligned() };
    if rsdp.rsdt_address == 0 {
        return 0;
    }
    let madt_addr = match unsafe { find_table_in_rsdt(rsdp.rsdt_address, *b"APIC") } {
        Some(addr) => addr,
        None => return 0,
    };

    let header = unsafe { (madt_addr as *const SdtHeader).read_unaligned() };
    let header_size = core::mem::size_of::<SdtHeader>();
    // MADT body starts with local_apic_address(u32) + flags(u32) before
    // the variable-length entries begin.
    let entries_start = madt_addr as usize + header_size + 8;
    let entries_end = madt_addr as usize + header.length as usize;

    let mut count = 0;
    let mut ptr = entries_start;
    while ptr + 2 <= entries_end && count < out.len() {
        let entry_type = unsafe { *(ptr as *const u8) };
        let entry_len = unsafe { *((ptr + 1) as *const u8) } as usize;
        if entry_len < 2 {
            break;
        }
        if entry_type == MADT_ENTRY_LOCAL_APIC && entry_len >= 8 {
            let apic_id = unsafe { *((ptr + 3) as *const u8) } as u32;
            let flags = unsafe { ((ptr + 4) as *const u32).read_unaligned() };
            if flags & MADT_LOCAL_APIC_ENABLED != 0 {
                out[count] = apic_id;
                count += 1;
            }
        }
        ptr += entry_len;
    }
    count
}

/// Fills `out` with every enabled processor's local APIC ID from the
/// MADT, with `bsp_apic_id` moved to index 0 (everything else keeps
/// discovery order), returning how many were found. Falls back to a
/// single-entry `[bsp_apic_id]` if ACPI tables aren't found, so
/// single-core operation still works.
pub unsafe fn discover_apic_ids(bsp_apic_id: u32, out: &mut [u32]) -> usize {
    let found = unsafe { discover_apic_ids_inner(out) };
    if found == 0 {
        out[0] = bsp_apic_id;
        return 1;
    }

    if let Some(bsp_pos) = out[..found].iter().position(|&id| id == bsp_apic_id) {
        out.swap(0, bsp_pos);
    }
    found
}
