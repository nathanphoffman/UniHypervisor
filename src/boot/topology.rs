// Computes how many cores run the shared unikernel image vs. how many get
// pulled aside as dedicated "bin execution" cores, and how physical RAM
// is split between them.
//
// reserved_cores = floor((physical_cores - 1) / 2): on an N-core machine,
// this many cores are set aside as reserved execution space for external
// binaries, paired one-to-one with the first `reserved_cores` unikernel
// slots (F1, F2, ...) in order -- each of those slots keeps its own core
// for its unikernel *and* gets an extra dedicated core sitting by. Every
// other slot just runs the shared unikernel on its own core with no
// reserved bin space: fine for small/short executions, but running a bin
// there blocks that slot's own unikernel until it finishes.
//
// RAM: each reserved slot's bin space gets a halving share of a bin
// budget (F1 the biggest, F2 half of that, F3 half again, ...); whatever
// isn't handed out that way is split equally across every unikernel slot
// for its own dedicated partition. If a machine has enough reserved cores
// that the halving series would squeeze the equal share toward zero, the
// whole bin side is scaled down to guarantee a minimum floor per slot --
// the halving math only behaves as a clean 50/25/12.5 split for small
// core counts (reserved_cores <= ~3); this keeps it sane beyond that.

pub const MAX_CORES: usize = 8;

const CARVEOUT_BASE: u32 = 0x0100_0000; // 16M -- past the hypervisor's own 4M-8M identity window
const MIN_KERNEL_RAM: u64 = 256 * 1024; // floor guarantee per unikernel slot
const BIN_BUDGET_NUM: u64 = 9; // up to 90% of usable RAM is eligible for bin space
const BIN_BUDGET_DEN: u64 = 10;

#[derive(Clone, Copy)]
pub struct Slot {
    pub apic_id: u32,
    pub partition_base: u32,
    pub kernel_ram_bytes: u32,
    pub has_bin: bool,
    pub bin_apic_id: u32,
    pub bin_base: u32,
    pub bin_ram_bytes: u32,
}

impl Slot {
    const fn empty() -> Slot {
        Slot {
            apic_id: 0,
            partition_base: 0,
            kernel_ram_bytes: 0,
            has_bin: false,
            bin_apic_id: 0,
            bin_base: 0,
            bin_ram_bytes: 0,
        }
    }
}

pub struct Topology {
    pub slots: [Slot; MAX_CORES],
    pub slot_count: usize,
    pub reserved_cores: usize,
}

impl Topology {
    pub const fn empty() -> Topology {
        Topology {
            slots: [Slot::empty(); MAX_CORES],
            slot_count: 0,
            reserved_cores: 0,
        }
    }
}

fn align_up_4k(addr: u32) -> u32 {
    (addr + 0xFFF) & !0xFFF
}

/// `apic_ids` must list every usable core's local APIC ID with the BSP's
/// own ID first (index 0) -- the rest (APs) follow in the order they'll
/// be started, unikernel APs before reserved bin-core APs.
pub fn plan(total_ram_bytes: u64, apic_ids: &[u32]) -> Topology {
    let total_cores = apic_ids.len().min(MAX_CORES).max(1);
    let reserved_cores = (total_cores - 1) / 2;
    let unikernel_count = total_cores - reserved_cores;

    let usable = total_ram_bytes.saturating_sub(CARVEOUT_BASE as u64);
    let bin_budget = usable * BIN_BUDGET_NUM / BIN_BUDGET_DEN;

    let mut bin_shares = [0u64; MAX_CORES];
    let mut bin_pool_sum: u64 = 0;
    for i in 0..reserved_cores {
        let share = bin_budget >> (i + 1); // 50%, 25%, 12.5%, ... of bin_budget
        bin_shares[i] = share;
        bin_pool_sum += share;
    }

    let min_equal_total = MIN_KERNEL_RAM * unikernel_count as u64;
    let mut equal_pool = usable.saturating_sub(bin_pool_sum);
    if equal_pool < min_equal_total && bin_pool_sum > 0 {
        let available_for_bin = usable.saturating_sub(min_equal_total);
        for share in bin_shares.iter_mut().take(reserved_cores) {
            *share = *share * available_for_bin / bin_pool_sum;
        }
        bin_pool_sum = available_for_bin;
        equal_pool = usable - bin_pool_sum;
    }
    let per_slot_kernel_ram = (equal_pool / unikernel_count as u64) as u32;

    let mut slots = [Slot::empty(); MAX_CORES];
    let mut cursor = CARVEOUT_BASE;
    for i in 0..unikernel_count {
        // Partition bases must be page-aligned: `AddressSpace::build`
        // masks physical addresses to 4KB boundaries when building page
        // table entries, so an unaligned base would silently point the
        // mapped page at different bytes than the loader actually wrote.
        cursor = align_up_4k(cursor);
        slots[i].apic_id = apic_ids[i];
        slots[i].partition_base = cursor;
        slots[i].kernel_ram_bytes = per_slot_kernel_ram;
        cursor += per_slot_kernel_ram;
    }
    for i in 0..reserved_cores {
        cursor = align_up_4k(cursor);
        slots[i].has_bin = true;
        slots[i].bin_apic_id = apic_ids[unikernel_count + i];
        slots[i].bin_base = cursor;
        slots[i].bin_ram_bytes = bin_shares[i] as u32;
        cursor += bin_shares[i] as u32;
    }

    Topology {
        slots,
        slot_count: unikernel_count,
        reserved_cores,
    }
}
