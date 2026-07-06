use core::fmt;

const COM1: u16 = 0x3f8;

pub struct SerialPort;

impl SerialPort {
    unsafe fn write_byte(&mut self, byte: u8) {
        unsafe {
            core::arch::asm!("out dx, al", in("dx") COM1, in("al") byte);
        }
    }
}

impl fmt::Write for SerialPort {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for byte in s.bytes() {
            unsafe {
                self.write_byte(byte);
            }
        }
        Ok(())
    }
}
