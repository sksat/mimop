//! Hazard3 PMP address and permission engine.

use crate::hazard3::Priv;
use crate::hazard3::config::Hazard3Config;

#[derive(Clone, Copy, Debug, Default)]
struct Region {
    addr: u32,
    cfg: u8,
    base: u32,
    mask: u32,
}

#[derive(Debug, Clone)]
pub(crate) struct Pmp {
    regions: [Region; 16],
    count: usize,
    grain: u8,
    hardwired: u16,
    m_bits: u16,
    enabled: u16,
    applies_m: u16,
    standard_permissions: bool,
}

impl Pmp {
    pub(crate) fn has_enabled(&self) -> bool {
        self.enabled != 0
    }
    pub(crate) fn applies_to_machine(&self) -> bool {
        self.applies_m != 0
    }
    pub(crate) fn new(cfg: &Hazard3Config) -> Self {
        assert!(cfg.pmp_regions <= 16 && cfg.pmp_grain <= 30);
        let mut this = Self {
            regions: [Region::default(); 16],
            count: cfg.pmp_regions as usize,
            grain: cfg.pmp_grain,
            hardwired: 0,
            m_bits: 0,
            enabled: 0,
            applies_m: 0,
            standard_permissions: cfg.pmp_standard_permissions,
        };
        let low = (1u32 << cfg.pmp_grain.saturating_sub(1)) - 1;
        for i in 0..this.count {
            if let Some(hw) = cfg.pmp_hardwired[i] {
                this.hardwired |= 1 << i;
                this.regions[i].addr = hw.addr & 0x3fff_ffff;
                this.regions[i].cfg = hw.cfg & 0x9f;
            } else {
                // hazard3_pmp.v:77-78 initializes hidden low address bits high.
                this.regions[i].addr = low;
            }
            this.decode(i);
        }
        this
    }
    fn decode(&mut self, i: usize) {
        let r = &mut self.regions[i];
        let bit = 1u16 << i;
        self.enabled &= !bit;
        self.applies_m &= !bit;
        if r.cfg & 0x18 != 0 {
            self.enabled |= bit;
            if r.cfg & 0x80 != 0 || self.m_bits & bit != 0 {
                self.applies_m |= bit;
            }
            if r.cfg & 0x18 == 0x10 {
                r.mask = !3;
            } else {
                let ones = r.addr.trailing_ones().min(30);
                let size_bits = (ones + 3).min(32);
                r.mask = if size_bits == 32 {
                    0
                } else {
                    u32::MAX << size_bits
                };
            }
            r.base = (r.addr << 2) & r.mask;
        }
    }
    pub(crate) fn read(&self, a: u16) -> u32 {
        match a {
            0x3a0..=0x3a3 => {
                let start = usize::from(a - 0x3a0) * 4;
                (0..4).fold(0, |v, offset| {
                    v | (u32::from(self.regions[start + offset].cfg) << (offset * 8))
                })
            }
            0x3b0..=0x3bf => {
                let i = usize::from(a - 0x3b0);
                if i >= self.count {
                    return 0;
                }
                let r = self.regions[i];
                let low = (1u32 << self.grain.saturating_sub(1)) - 1;
                // hazard3_pmp.v:132-143 clears low bits in NAPOT, despite its comment.
                if self.hardwired & (1 << i) == 0 && r.cfg & 0x18 != 0 {
                    r.addr & !low
                } else {
                    r.addr
                }
            }
            0xbd0 => u32::from(self.m_bits),
            _ => 0,
        }
    }
    pub(crate) fn write(&mut self, a: u16, v: u32) {
        match a {
            0x3a0..=0x3a3 => {
                let start = usize::from(a - 0x3a0) * 4;
                for offset in 0..4 {
                    let i = start + offset;
                    if i >= self.count
                        || self.hardwired & (1 << i) != 0
                        || self.regions[i].cfg & 0x80 != 0
                    {
                        continue;
                    }
                    let mut cfg = (v >> (offset * 8)) as u8 & 0x9f;
                    let mode = cfg & 0x18;
                    if mode == 0x08 || (mode == 0x10 && self.grain > 0) {
                        cfg &= !0x18;
                    }
                    self.regions[i].cfg = cfg;
                    self.decode(i);
                }
            }
            0x3b0..=0x3bf => {
                let i = usize::from(a - 0x3b0);
                if i < self.count
                    && self.hardwired & (1 << i) == 0
                    && self.regions[i].cfg & 0x80 == 0
                {
                    let low = (1u32 << self.grain.saturating_sub(1)) - 1;
                    self.regions[i].addr = (v & 0x3fff_ffff) | low;
                    self.decode(i);
                }
            }
            0xbd0 => {
                let count_mask = (1u32 << self.count) - 1;
                self.m_bits = (v & count_mask & !u32::from(self.hardwired)) as u16;
                for i in 0..self.count {
                    self.decode(i);
                }
            }
            _ => {}
        }
    }
    pub(crate) fn permits_data(&self, addr: u32, priv_mode: Priv, read: bool, write: bool) -> bool {
        if priv_mode == Priv::Machine && self.applies_m == 0 {
            return true;
        }
        for i in 0..self.count {
            let r = self.regions[i];
            if self.enabled & (1 << i) != 0 && addr & r.mask == r.base {
                if priv_mode == Priv::Machine && self.applies_m & (1 << i) == 0 {
                    return true;
                }
                // RP2350-E6 uses X/W/R; Hazard3 7d37029 corrected R/W/X.
                let read_bit = if self.standard_permissions { 1 } else { 4 };
                return (!read || r.cfg & read_bit != 0) && (!write || r.cfg & 2 != 0);
            }
        }
        priv_mode == Priv::Machine
    }
    pub(crate) fn permits_fetch(&self, addr: u32, len: u32, priv_mode: Priv) -> bool {
        if self.enabled == 0 {
            return priv_mode == Priv::Machine;
        }
        // hazard3_pmp.v:260-276 makes a partial instruction match fatal even
        // in M-mode when the matching region is unlocked.
        for i in 0..self.count {
            let r = self.regions[i];
            if self.enabled & (1 << i) == 0 {
                continue;
            }
            let first = addr & r.mask == r.base;
            let second = addr.wrapping_add(2) & r.mask == r.base;
            if first || second {
                if len == 4 && first != second {
                    return false;
                }
                // RP2350-E6 places execute at bit 0 (datasheet 3.8.8).
                return (priv_mode == Priv::Machine && self.applies_m & (1 << i) == 0)
                    || r.cfg & (if self.standard_permissions { 4 } else { 1 }) != 0;
            }
        }
        priv_mode == Priv::Machine
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn standard_permission_order() {
        let cfg = Hazard3Config {
            pmp_standard_permissions: true,
            ..Hazard3Config::default()
        };
        let mut p = Pmp::new(&cfg);
        p.write(0x3b0, 0x2000_0003);
        p.write(0x3a0, 0x19);
        assert!(p.permits_data(0x8000_0000, Priv::User, true, false));
        assert!(!p.permits_fetch(0x8000_0000, 4, Priv::User));
        p.write(0x3a0, 0x1c);
        assert!(!p.permits_data(0x8000_0000, Priv::User, true, false));
        assert!(p.permits_fetch(0x8000_0000, 4, Priv::User));
    }

    #[test]
    fn lock_and_machine_mask() {
        let mut p = Pmp::new(&Hazard3Config::default());
        p.write(0x3b0, 0x803);
        p.write(0x3a0, 0x9f);
        p.write(0x3b0, 0x903);
        p.write(0x3a0, 0);
        assert_eq!(p.read(0x3b0), 0x800);
        assert_eq!(p.read(0x3a0), 0x9f);
        assert!(p.permits_data(0x2000, Priv::Machine, true, true));
        assert!(!p.permits_data(0x3000, Priv::User, true, false));

        let mut p = Pmp::new(&Hazard3Config::rp2350(0));
        p.write(0xbd0, u32::MAX);
        assert_eq!(p.read(0xbd0), 0xff);
        p.write(0x3b9, 0);
        p.write(0x3a2, 0);
        assert_eq!(p.read(0x3b9), 0x13ff_ffff);
        assert_eq!(p.read(0x3a2), 0x001f_1f1f);
    }

    #[test]
    fn pmpcfgm_applies_unlocked_region_to_machine() {
        let mut p = Pmp::new(&Hazard3Config::default());
        p.write(0x3b0, 0x803);
        p.write(0x3a0, 0x18);
        assert!(p.permits_data(0x2000, Priv::Machine, true, false));
        p.write(0xbd0, 1);
        assert!(!p.permits_data(0x2000, Priv::Machine, true, false));
        p.write(0xbd0, 0);
        assert!(p.permits_data(0x2000, Priv::Machine, true, false));
    }

    fn reference_match(
        entries: &[(u32, u8); 8],
        m_bits: u8,
        address: u32,
        user: bool,
        read: bool,
        write: bool,
    ) -> bool {
        for (i, &(addr, cfg)) in entries.iter().enumerate() {
            if cfg & 0x18 == 0 {
                continue;
            }
            let trailing = addr.trailing_ones().min(30);
            let bits = (trailing + 3).min(32);
            let mask = if bits == 32 { 0 } else { u32::MAX << bits };
            if address & mask != (addr << 2) & mask {
                continue;
            }
            if !user && cfg & 0x80 == 0 && m_bits & (1 << i) == 0 {
                return true;
            }
            return (!read || cfg & 4 != 0) && (!write || cfg & 2 != 0);
        }
        !user
    }

    proptest! {
        #[test]
        fn random_writes_match_reference(
            writes in prop::collection::vec((0u8..24, any::<u32>()), 0..64),
            m_bits in any::<u8>(),
            address in any::<u32>(),
            user in any::<bool>(),
            read in any::<bool>(),
            write in any::<bool>(),
        ) {
            let mut p = Pmp::new(&Hazard3Config::default());
            let mut entries = [(3u32, 0u8); 8];
            for (selector, value) in writes {
                let i = usize::from(selector % 8);
                if selector < 8 {
                    p.write(0x3b0 + i as u16, value);
                    if entries[i].1 & 0x80 == 0 {
                        entries[i].0 = (value & 0x3fff_ffff) | 3;
                    }
                } else {
                    let a = 0x3a0 + (i / 4) as u16;
                    let mut word = p.read(a);
                    let shift = (i % 4) * 8;
                    word = (word & !(0xff << shift)) | ((value & 0xff) << shift);
                    p.write(a, word);
                    for (j, entry) in entries.iter_mut().enumerate().skip(i / 4 * 4).take(4) {
                        if entry.1 & 0x80 != 0 { continue; }
                        let mut cfg = ((word >> ((j % 4) * 8)) as u8) & 0x9f;
                        if matches!(cfg & 0x18, 0x08 | 0x10) { cfg &= !0x18; }
                        entry.1 = cfg;
                    }
                }
            }
            p.write(0xbd0, u32::from(m_bits));
            let mode = if user { Priv::User } else { Priv::Machine };
            prop_assert_eq!(p.permits_data(address, mode, read, write), reference_match(&entries, m_bits, address, user, read, write));
            for (i, entry) in entries.iter().enumerate() {
                let low = if entry.1 & 0x18 != 0 { 0 } else { 3 };
                prop_assert_eq!(p.read(0x3b0 + i as u16), (entry.0 & !3) | low);
            }
        }
    }
}
