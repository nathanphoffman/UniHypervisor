// Boot-time firmware discovery (ACPI/MADT, Multiboot info) and the
// resource-allocation math that turns what's discovered into a topology.

pub(crate) mod acpi;
pub(crate) mod multiboot;
pub(crate) mod topology;
