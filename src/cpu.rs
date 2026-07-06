// Raw x86 hardware control: ports, the serial UART, interrupts (IDT),
// both legacy PICs, the local APIC, and paging/address spaces -- anything
// here pokes real CPU/hardware state directly.

pub(crate) mod apic;
pub(crate) mod idt;
pub(crate) mod io;
pub(crate) mod paging;
pub(crate) mod pic;
pub(crate) mod serial;
