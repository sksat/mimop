#[allow(dead_code)]
pub mod elf;
use essiun_core::bus::{AccessWidth, BusAccessKind, BusAccessor, BusError};
use std::collections::HashMap;

pub struct Ram {
    pub bytes: HashMap<u32, u8>,
    pub fault_read32: Option<u32>,
    pub fault_write32: Option<u32>,
    pub exclusive_read_ok: bool,
    pub exclusive_write_ok: bool,
    pub exclusive_write_fault: bool,
}
impl Ram {
    pub fn new() -> Self {
        Self {
            bytes: HashMap::new(),
            fault_read32: None,
            fault_write32: None,
            exclusive_read_ok: true,
            exclusive_write_ok: true,
            exclusive_write_fault: false,
        }
    }
    pub fn load(&mut self, addr: u32, data: &[u8]) {
        for (i, &v) in data.iter().enumerate() {
            self.bytes.insert(addr.wrapping_add(i as u32), v);
        }
    }
    #[allow(dead_code)] // Shared fixture bus; not every integration test reads words.
    pub fn word(&self, addr: u32) -> u32 {
        u32::from_le_bytes(std::array::from_fn(|i| {
            *self.bytes.get(&(addr + i as u32)).unwrap_or(&0)
        }))
    }
    fn read(&self, addr: u32, n: usize) -> Result<u32, BusError> {
        let mut v = 0;
        for i in 0..n {
            v |= u32::from(
                *self
                    .bytes
                    .get(&(addr + i as u32))
                    .ok_or(BusError::Unmapped {
                        address: addr + i as u32,
                    })?,
            ) << (8 * i)
        }
        Ok(v)
    }
    fn write(&mut self, addr: u32, n: usize, v: u32) -> Result<(), BusError> {
        for i in 0..n {
            self.bytes.insert(addr + i as u32, (v >> (8 * i)) as u8);
        }
        Ok(())
    }
}
impl BusAccessor<()> for Ram {
    fn probe(
        &self,
        _: &(),
        address: u32,
        _: AccessWidth,
        kind: BusAccessKind,
    ) -> Result<(), BusError> {
        if kind == BusAccessKind::Write && self.exclusive_write_fault {
            Err(BusError::Unmapped { address })
        } else {
            Ok(())
        }
    }
    fn read8(&mut self, _: &(), a: u32) -> Result<u8, BusError> {
        self.read(a, 1).map(|v| v as u8)
    }
    fn read16(&mut self, _: &(), a: u32) -> Result<u16, BusError> {
        self.read(a, 2).map(|v| v as u16)
    }
    fn read32(&mut self, _: &(), a: u32) -> Result<u32, BusError> {
        if self.fault_read32 == Some(a) {
            return Err(BusError::Unmapped { address: a });
        }
        self.read(a, 4)
    }
    fn write8(&mut self, _: &(), a: u32, v: u8) -> Result<(), BusError> {
        self.write(a, 1, v as u32)
    }
    fn write16(&mut self, _: &(), a: u32, v: u16) -> Result<(), BusError> {
        self.write(a, 2, v as u32)
    }
    fn write32(&mut self, _: &(), a: u32, v: u32) -> Result<(), BusError> {
        if self.fault_write32 == Some(a) {
            return Err(BusError::Unmapped { address: a });
        }
        self.write(a, 4, v)
    }
    fn read_exclusive_status(
        &mut self,
        c: &(),
        a: u32,
        w: AccessWidth,
    ) -> Result<(u32, bool), BusError> {
        Ok((self.read_exclusive(c, a, w)?, self.exclusive_read_ok))
    }
    fn write_exclusive(
        &mut self,
        _: &(),
        a: u32,
        _: AccessWidth,
        v: u32,
    ) -> Result<bool, BusError> {
        if self.exclusive_write_fault {
            return Err(BusError::Unmapped { address: a });
        }
        if self.exclusive_write_ok {
            self.write(a, 4, v)?;
            Ok(true)
        } else {
            Ok(false)
        }
    }
}
