use super::*;

impl<T: DapTarget, R: Read, W: Write> BmpServer<T, R, W> {
    pub(super) fn fail(&mut self) {
        self.dap.ctrl |= 32;
        self.dap.fault = true;
    }
    pub(super) fn transfer(
        &mut self,
        i: u8,
        mut addr: u32,
        mut data: &mut [u8],
        write: bool,
    ) -> bool {
        if T::ap(i).is_none() || self.dap.ctrl & 32 != 0 {
            self.fail();
            return false;
        }
        while !data.is_empty() {
            let n = data.len().min(4 - (addr as usize & 3));
            let (chunk, rest) = data.split_at_mut(n);
            let ok = if write {
                self.sys.write(i, addr, chunk)
            } else {
                self.sys.read(i, addr, chunk)
            };
            if !ok {
                self.fail();
                return false;
            }
            addr = addr.wrapping_add(n as u32);
            data = rest;
        }
        true
    }
    fn access(&mut self, i: u8, reg: u16, value: Option<u32>) -> u32 {
        let Port { csw, tar } = self.dap.ports[i as usize];
        let (addr, size) = if reg == 12 {
            let size = 1usize << (csw & 7);
            if size > 4 || !(tar as usize).is_multiple_of(size) {
                self.fail();
                return 0;
            }
            (tar, size)
        } else {
            (tar & !15 | u32::from(reg & 12), 4)
        };
        let lane = addr as usize & 3;
        let mut bytes = value.unwrap_or_default().to_le_bytes();
        if self.transfer(i, addr, &mut bytes[lane..lane + size], value.is_some())
            && reg == 12
            && (csw >> 4) & 3 == 1
        {
            // ADIv5 guarantees increment within a 1 KiB page only.
            self.dap.ports[i as usize].tar = (tar & !1023) | (tar.wrapping_add(size as u32) & 1023);
        }
        u32::from_le_bytes(bytes)
    }
    pub(super) fn selected_read(&mut self, a: u16) -> u32 {
        self.ap_read(self.dap.select >> 24, (self.dap.select as u16 & 0xf0) | a)
    }
    pub(super) fn selected_write(&mut self, a: u16, v: u32) {
        self.ap_write(
            self.dap.select >> 24,
            (self.dap.select as u16 & 0xf0) | a,
            v,
        )
    }
    pub(super) fn ap_read(&mut self, i: u32, a: u16) -> u32 {
        let i = i as u8;
        let Some(ap) = T::ap(i) else { return 0 };
        let p = self.dap.ports[i as usize];
        self.dap.rdbuff = match a {
            0 => p.csw,
            4 => p.tar,
            12 | 16 | 20 | 24 | 28 => self.access(i, a, None),
            0xfc => ap.idr,
            0xf8 => ap.base,
            0xf4 => ap.cfg,
            _ => 0,
        };
        self.dap.rdbuff
    }
    pub(super) fn ap_write(&mut self, i: u32, a: u16, v: u32) {
        let p = &mut self.dap.ports[i as usize];
        match a {
            0 => p.csw = v | 64,
            4 => p.tar = v,
            12 | 16 | 20 | 24 | 28 => {
                self.access(i as u8, a, Some(v));
            }
            _ => {}
        }
    }
    pub(super) fn dp_read(&self, a: u16) -> u32 {
        let bank = if a > 12 {
            u32::from(a >> 4)
        } else {
            self.dap.select & 15
        };
        match a & 15 {
            0 => T::DPIDR,
            4 => match bank {
                0 => self.dap.ctrl,
                2 => T::TARGETID,
                3 => self.dap.current_targetsel & 0xf0000000 | 1,
                _ => 0,
            },
            8 => self.dap.select,
            12 => self.dap.rdbuff,
            _ => 0,
        }
    }
    pub(super) fn dp_write(&mut self, a: u16, v: u32) {
        match a {
            0 if v & 4 != 0 => self.dap.ctrl &= !32,
            4 => {
                let req = v & 0x50000000;
                self.dap.ctrl = self.dap.ctrl & 32 | req | (req << 1)
            }
            8 => self.dap.select = v,
            12 => self.dap.current_targetsel = v,
            _ => {}
        }
    }
}
