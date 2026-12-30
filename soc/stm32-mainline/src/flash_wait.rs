//! Preflight while a bank is busy. A blocked load must not retire, touch MMIO,
//! or partially update an LDM. Reuse the CPU decoder on a private register copy.
use mimop_core::bus::{BusAccessor, BusError};

pub struct ReadProbe<F> {
    read: F,
    pub blocked: bool,
}
impl<F: Fn(u32, usize) -> Option<u32>> ReadProbe<F> {
    pub fn new(read: F) -> Self {
        Self {
            read,
            blocked: false,
        }
    }
    fn load(&mut self, a: u32, n: usize) -> Result<u32, BusError> {
        (self.read)(a, n).ok_or_else(|| {
            self.blocked = true;
            BusError::Unmapped { address: a }
        })
    }
}
impl<F: Fn(u32, usize) -> Option<u32>> BusAccessor<()> for ReadProbe<F> {
    fn read8(&mut self, _: &(), a: u32) -> Result<u8, BusError> {
        self.load(a, 1).map(|v| v as u8)
    }
    fn read16(&mut self, _: &(), a: u32) -> Result<u16, BusError> {
        self.load(a, 2).map(|v| v as u16)
    }
    fn read32(&mut self, _: &(), a: u32) -> Result<u32, BusError> {
        self.load(a, 4)
    }
    fn write8(&mut self, _: &(), _: u32, _: u8) -> Result<(), BusError> {
        Ok(())
    }
    fn write16(&mut self, _: &(), _: u32, _: u16) -> Result<(), BusError> {
        Ok(())
    }
    fn write32(&mut self, _: &(), _: u32, _: u32) -> Result<(), BusError> {
        Ok(())
    }
}
