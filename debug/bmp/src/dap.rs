use super::*;
impl<T: DapTarget, R: Read, W: Write> BmpServer<T, R, W> {
    pub(super) fn dap_read(&mut self, addr: u32) -> u32 {
        // addr bit 0 distinguishes DP (0) vs AP (1) in raw access
        let is_ap = addr & 1 != 0;
        let reg = ((addr >> 1) & 0x3) as u16 * 4;

        if is_ap {
            self.ap_read((self.dap.select >> 24) & 0xFF, reg)
        } else {
            match reg {
                0x00 => T::DPIDR,
                0x04 => 0xF000_0000, // CTRL/STAT
                0x08 => self.dap.select,
                _ => 0,
            }
        }
    }

    pub(super) fn dap_write(&mut self, addr: u32, value: u32) {
        let is_ap = addr & 1 != 0;
        let reg = ((addr >> 1) & 0x3) as u16 * 4;

        if is_ap {
            self.ap_write((self.dap.select >> 24) & 0xFF, reg, value);
        } else if reg == 0x08 {
            self.dap.select = value;
        }
    }

    fn advance_tar(&mut self) {
        if (self.dap.csw >> 4) & 3 == 1 {
            self.dap.tar = self.dap.tar.wrapping_add(4);
        }
    }

    pub(super) fn ap_read(&mut self, apsel: u32, addr: u16) -> u32 {
        let i = apsel as u8;
        let Some(ap) = T::ap(i) else { return 0 };
        match addr {
            0 => self.dap.csw,
            4 => self.dap.tar,
            0x0c => {
                let mut data = [0; 4];
                self.sys.read(i, self.dap.tar, &mut data);
                self.advance_tar();
                u32::from_le_bytes(data)
            }
            0xfc => ap.idr,
            0xf8 => ap.base,
            0xf4 => ap.cfg,
            _ => 0,
        }
    }

    pub(super) fn ap_write(&mut self, apsel: u32, addr: u16, value: u32) {
        let i = apsel as u8;
        if T::ap(i).is_none() {
            return;
        }
        match addr {
            0 => self.dap.csw = value,
            4 => self.dap.tar = value,
            0x0c => {
                self.sys.write(i, self.dap.tar, &value.to_le_bytes());
                self.advance_tar();
            }
            _ => {}
        }
    }

    pub(super) fn dp_read(&self, addr: u16) -> u32 {
        // DP address encoding: upper nibble = bank, lower nibble = register offset
        // probe-rs sends TARGETID as 0x24 (bank 2, offset 0x04)
        // SWD wire-level uses SELECT.DPBANKSEL + header A2:A3
        let (bank, offset) = if addr > 0x0C {
            // Encoded address from ADIv5 high-level commands
            ((addr >> 4) as u32, addr & 0x0F)
        } else {
            // Raw offset from SWD wire-level (use SELECT.DPBANKSEL)
            ((self.dap.select & 0xF), addr)
        };

        match offset {
            // DPIDR (0x00): readable from any bank
            0x00 => T::DPIDR,
            // CTRL/STAT (0x04): bank-sensitive
            0x04 => match bank {
                0 => 0xF000_0000, // CTRL/STAT: powered up
                2 => T::TARGETID,
                3 => {
                    // DLPIDR: instance ID from TARGETSEL[31:28], protocol version 1
                    let instance = (self.dap.current_targetsel >> 28) & 0xF;
                    (instance << 28) | 0x0000_0001
                }
                _ => 0,
            },
            // SELECT (0x08): not banked
            0x08 => self.dap.select,
            // RDBUFF (0x0C): not banked
            0x0C => 0,
            _ => 0,
        }
    }

    pub(super) fn dp_write(&mut self, addr: u16, value: u32) {
        match addr {
            0x04 => {} // CTRL/STAT write — ignore (power-up request etc.)
            0x08 => self.dap.select = value,
            // TARGETSEL (0x0C): update current DP for multidrop
            // (actual access routing remains core0 — multidrop is accepted
            // but not fully routed, which is correct for single-core targets)
            0x0C => self.dap.current_targetsel = value,
            _ => {}
        }
    }
}
