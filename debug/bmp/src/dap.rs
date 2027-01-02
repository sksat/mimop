use super::*;

// ADIv5 DP and MEM-AP (IHI 0031). Read/write aliases share an offset.
const DP_DPIDR_ABORT: u16 = 0;
const DP_CTRL_STAT: u16 = 4;
const DP_SELECT: u16 = 8;
pub(super) const DP_RDBUFF_TARGETSEL: u16 = 12;
pub(super) const STICKYERR: u32 = 1 << 5;
const STKERRCLR: u32 = 1 << 2;
const POWER_REQUESTS: u32 = (1 << 28) | (1 << 30);
const AP_CSW: u16 = 0;
const AP_TAR: u16 = 4;
const AP_DRW: u16 = 12;
const AP_BD0: u16 = 16;
const AP_BD1: u16 = 20;
const AP_BD2: u16 = 24;
const AP_BD3: u16 = 28;
const AP_CFG: u16 = 0xf4;
const AP_BASE: u16 = 0xf8;
const AP_IDR: u16 = 0xfc;
const CSW_SIZE_MASK: u32 = 7;
const CSW_INCREMENT_MASK: u32 = 3 << 4;
const APSEL_SHIFT: u32 = 24;
const APBANKSEL: u16 = 0xf0;
pub(super) const REGISTER_MASK: u16 = 0xc;

impl<T: DapTarget> Dap<T> {
    pub(super) fn fail(&mut self) {
        self.dap.ctrl |= STICKYERR;
        self.dap.fault = true;
    }
    pub(super) fn transfer(
        &mut self,
        i: u8,
        csw: u32,
        mut addr: u32,
        mut data: &mut [u8],
        write: bool,
    ) -> bool {
        if T::ap(i).is_none() || self.dap.ctrl & STICKYERR != 0 {
            self.fail();
            return false;
        }
        self.sys.select_dp((self.dap.current_targetsel >> 28) as u8);
        while !data.is_empty() {
            let n = data.len().min(4 - (addr as usize & 3));
            let (chunk, rest) = data.split_at_mut(n);
            let ok = self.sys.permits(i, csw, addr)
                && if write {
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
        let (addr, size) = if reg == AP_DRW {
            let size = 1usize << (csw & CSW_SIZE_MASK);
            if size > 4 || !(tar as usize).is_multiple_of(size) {
                self.fail();
                return 0;
            }
            (tar, size)
        } else {
            (tar & !15 | u32::from(reg & REGISTER_MASK), 4)
        };
        let lane = addr as usize & 3;
        let mut bytes = value.unwrap_or_default().to_le_bytes();
        if self.transfer(i, csw, addr, &mut bytes[lane..lane + size], value.is_some())
            && reg == AP_DRW
            && csw & CSW_INCREMENT_MASK == CSW_INCREMENT_SINGLE
        {
            // ADIv5 guarantees increment within a 1 KiB page only.
            self.dap.ports[i as usize].tar = (tar & !1023) | (tar.wrapping_add(size as u32) & 1023);
        }
        u32::from_le_bytes(bytes)
    }
    const V3: bool = (T::DPIDR >> 12) & 15 == 3;
    fn apv2(&mut self, a: u16, write: Option<u32>) -> u32 {
        let addr =
            (u64::from(self.dap.select1) << 32) | u64::from(self.dap.select & !15) | u64::from(a);
        if addr & 0xf00 == 0xd00
            && let Some(i) = T::mem_ap(addr & !0xfff)
        {
            let reg = addr as u16 & 255;
            if let Some(v) = write {
                self.ap_write(i.into(), reg, v);
                return 0;
            }
            return self.ap_read(i.into(), reg);
        }
        self.sys.root_access(addr, write)
    }
    pub(super) fn selected_read(&mut self, a: u16) -> u32 {
        if Self::V3 {
            return self.apv2(a, None);
        }
        self.ap_read(
            self.dap.select >> APSEL_SHIFT,
            (self.dap.select as u16 & APBANKSEL) | a,
        )
    }
    pub(super) fn selected_write(&mut self, a: u16, v: u32) {
        if Self::V3 {
            self.apv2(a, Some(v));
            return;
        }
        self.ap_write(
            self.dap.select >> APSEL_SHIFT,
            (self.dap.select as u16 & APBANKSEL) | a,
            v,
        )
    }
    pub(super) fn ap_read(&mut self, i: u32, a: u16) -> u32 {
        let i = i as u8;
        let Some(ap) = T::ap(i) else { return 0 };
        if let Some(r) = self.sys.ap_register(i, a, None) {
            self.dap.rdbuff = r.unwrap_or_else(|_| {
                self.fail();
                0
            });
            return self.dap.rdbuff;
        }
        let p = self.dap.ports[i as usize];
        self.dap.rdbuff = match a {
            AP_CSW => self.sys.csw(i, p.csw),
            AP_TAR => p.tar,
            AP_DRW | AP_BD0 | AP_BD1 | AP_BD2 | AP_BD3 => self.access(i, a, None),
            AP_IDR => ap.idr,
            AP_BASE => ap.base,
            AP_CFG => ap.cfg,
            _ => 0,
        };
        self.dap.rdbuff
    }
    pub(super) fn ap_write(&mut self, i: u32, a: u16, v: u32) {
        // An absent AP reads as zero (so IDR = 0 ends AP discovery) and ignores writes.
        if T::ap(i as u8).is_none() {
            return;
        }
        if let Some(r) = self.sys.ap_register(i as u8, a, Some(v)) {
            if r.is_err() {
                self.fail()
            }
            return;
        }
        let p = &mut self.dap.ports[i as usize];
        match a {
            AP_CSW => p.csw = v | CSW_DEVICE_EN,
            AP_TAR => p.tar = v,
            AP_DRW | AP_BD0 | AP_BD1 | AP_BD2 | AP_BD3 => {
                self.access(i as u8, a, Some(v));
            }
            _ => {}
        }
    }
    pub(super) fn dp_read(&self, a: u16) -> u32 {
        let bank = if a > DP_RDBUFF_TARGETSEL {
            u32::from(a >> 4)
        } else {
            self.dap.select & 15
        };
        match a & 15 {
            DP_DPIDR_ABORT if Self::V3 => match bank {
                0 => T::DPIDR,
                1 => 32,
                2 => 1,
                _ => 0,
            },
            DP_DPIDR_ABORT => T::DPIDR,
            DP_CTRL_STAT => match bank {
                0 => self.dap.ctrl,
                5 if Self::V3 => self.dap.select1,
                2 => T::TARGETID,
                3 => self.dap.current_targetsel & 0xf0000000 | 1,
                _ => 0,
            },
            DP_SELECT => self.dap.select,
            DP_RDBUFF_TARGETSEL => self.dap.rdbuff,
            _ => 0,
        }
    }
    pub(super) fn dp_write(&mut self, a: u16, v: u32) {
        match a {
            DP_DPIDR_ABORT if v & STKERRCLR != 0 => self.dap.ctrl &= !STICKYERR,
            DP_CTRL_STAT if Self::V3 && self.dap.select & 15 == 5 => self.dap.select1 = v,
            DP_CTRL_STAT => {
                let req = v & POWER_REQUESTS;
                if self.dap.current_targetsel >> 28 == 15 && (req ^ self.dap.ctrl) & (1 << 28) != 0
                {
                    self.sys.rescue_request(req & (1 << 28) != 0);
                }
                self.dap.ctrl = self.dap.ctrl & STICKYERR | req | (req << 1)
            }
            DP_SELECT => self.dap.select = v,
            DP_RDBUFF_TARGETSEL => {
                let old = self.dap.current_targetsel;
                if v != old {
                    let mut next = self.inactive.remove(&v).unwrap_or_default();
                    next.current_targetsel = v;
                    self.inactive
                        .insert(old, std::mem::replace(&mut self.dap, next));
                }
            }
            _ => {}
        }
    }
}
