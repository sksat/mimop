//! RM0390 §11, RM0351 §16, RM0433 §22. Bank control and timing registers.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Fmc([u32; 24], usize);

const RESET: [u32; 24] = [
    0x30db, 0xfffffff, 0x30d2, 0xfffffff, 0x30d2, 0xfffffff, 0x30d2, 0xfffffff, 0x18, 0x40,
    0xfcfcfcfc, 0xfcfcfcfc, 0, 0xfffffff, 0xfffffff, 0xfffffff, 0xfffffff, 0x2d0, 0x2d0, 0xfffffff,
    0xfffffff, 0, 0, 0,
];
impl Default for Fmc {
    fn default() -> Self {
        Self(RESET, 0)
    }
}
impl Fmc {
    fn index(offset: u32) -> Option<usize> {
        Some(match offset {
            0..=0x1c => offset / 4,
            0x80..=0x8c => 8 + (offset - 0x80) / 4,
            0x94 => 12,
            0x104 | 0x10c | 0x114 | 0x11c => 13 + (offset - 0x104) / 8,
            0x140..=0x158 => 17 + (offset - 0x140) / 4,
            _ => return None,
        } as usize)
    }
    pub fn read(&self, offset: u32) -> Option<u32> {
        Some(self.0[Self::index(offset)?])
    }
    pub fn implemented(offset: u32, sdram: bool) -> bool {
        (sdram || offset < 0x140) && Self::index(offset).is_some()
    }
    pub fn write_connected(&mut self, offset: u32, v: u32, lanes: u32) -> Result<(), &'static str> {
        let i = Self::index(offset).ok_or("FMC register")?;
        if i == 0 {
            let bcr = super::merge(self.0[0], v, lanes, 0x833ffb7f);
            if bcr >> 24 & 3 == 3 {
                return Err("reserved FMC BMAP");
            }
            self.0[0] = bcr;
            return Ok(());
        }
        self.update(i, v, lanes, false)
    }
    pub fn write_unbonded(&mut self, offset: u32, v: u32, lanes: u32) -> Result<(), &'static str> {
        let i = Self::index(offset).ok_or("FMC register")?;
        if i == 21 && v & lanes & 7 != 0 {
            return Err("FMC SDRAM command without bonded pins");
        }
        self.update(i, v, lanes, false)
    }
    pub fn write(&mut self, offset: u32, v: u32, lanes: u32) -> Result<(), &'static str> {
        self.update(Self::index(offset).ok_or("FMC register")?, v, lanes, true)
    }
    fn update(&mut self, i: usize, v: u32, lanes: u32, h7: bool) -> Result<(), &'static str> {
        let mask = match i {
            0 if h7 => 0x833ffb7f,
            0 => 0x003ffb7f,
            2 | 4 | 6 => 0x003ffb7f,
            1 | 3 | 5 | 7 => 0x3fffffff,
            8 => 0xffe76,
            9 => 0x3f,
            10 | 11 => u32::MAX,
            13..=16 => 0x300fffff,
            17 | 18 | 22 => 0x7fff,
            19 | 20 => 0xfffffff,
            21 => 0x7fffff,
            _ => 0,
        };
        let old = self.0[i];
        let new = super::merge(old, v, lanes, mask);
        if h7
            && (matches!(i, 0 | 2 | 4 | 6) && new & !old & 1 != 0
                || i == 0 && new >> 31 != 0
                || i == 8 && new & 4 != 0
                || i == 21 && new & 7 != 0)
        {
            return Err("FMC external memory enable or command");
        }
        if i == 8 && new & 64 == 0 {
            self.1 = 0;
            self.0[12] = 0;
        }
        self.0[i] = new;
        Ok(())
    }
}

impl Fmc {
    // RM0433 §22.8.6 Table 196. One parity pair per bit of the page bit address.
    pub fn nand_data(&mut self, byte: u8) {
        let size = self.0[8] >> 17 & 7;
        if self.0[8] & 64 == 0 || size > 5 || self.1 >= 256 << size {
            return;
        }
        for bit in 0..8 {
            if byte & (1 << bit) != 0 {
                let address = self.1 * 8 + bit;
                for i in 0..11 + size {
                    self.0[12] ^= 1 << ((2 * i) as usize + ((address >> i) & 1));
                }
            }
        }
        self.1 += 1;
    }
}

// RM0433 §22.9. Zero contention, clock units converted at command issue.
#[derive(Default, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Sdram {
    phase: [u8; 2],
    ready: [u64; 2],
    refresh: Option<(u64, u64)>,
    pulses: u64,
}
impl Sdram {
    // Only an unserviceable second pulse needs to wake the scheduler.
    pub fn deadline(&self, f: &Fmc) -> Option<u64> {
        let (next, period) = self.refresh?;
        let due = next.checked_add(period)?;
        (f.0[23] & 1 == 0 && self.ready.iter().any(|&t| t > due)).then_some(due)
    }
    pub fn irq(&self, f: &Fmc) -> bool {
        f.0[23] & 1 != 0 && f.0[22] & (1 << 14) != 0
    }
    pub fn advance(&mut self, f: &mut Fmc, now: u64) {
        if self.deadline(f).is_some_and(|due| due <= now) {
            f.0[23] |= 1;
        }
        if self.refresh.is_some_and(|(next, period)| {
            next <= now && self.ready.iter().any(|&t| t > now) && now - next < period
        }) {
            return;
        }

        if let Some((next, period)) = self.refresh
            && now >= next
            && period != 0
        {
            let count = (now - next) / period + 1;
            self.pulses = self.pulses.wrapping_add(count);
            self.refresh = Some((next.saturating_add(count.saturating_mul(period)), period));
        }
    }
    pub fn valid(&self) -> bool {
        self.phase.iter().all(|&p| p <= 4) && self.refresh.is_none_or(|(_, p)| p != 0)
    }
    pub fn accessible(&self, i: usize, now: u64, f: &Fmc) -> bool {
        self.phase[i] == 4
            && now >= self.ready[i]
            && self.refresh.is_some()
            && f.0[23] & (6 << (2 * i)) == 0
    }
    pub fn write(
        &mut self,
        f: &mut Fmc,
        offset: u32,
        v: u32,
        lanes: u32,
        now: u64,
        ratio: (u64, u64),
        cpu: u32,
        attached: [bool; 2],
    ) -> Result<(), &'static str> {
        self.advance(f, now);
        let div = f.0[17] >> 10 & 3;
        let ticks = |cycles: u32| (u64::from(cycles) * u64::from(div) * ratio.0).div_ceil(ratio.1);
        if offset == 0x154 {
            let value = super::merge(f.0[22], v, lanes, 0x7ffe);
            let count = value >> 1 & 8191;
            if count != 0 && (div < 2 || count < 41) {
                return Err("FMC SDRAM refresh count or clock");
            }
            if v & lanes & 1 != 0 {
                f.0[23] &= !1;
            }
            f.0[22] = value;
            let period = ticks(count + 1);
            self.refresh = (count != 0).then_some((now.saturating_add(period), period));
            return Ok(());
        }
        let command = super::merge(f.0[21], v, lanes, 0x7fffff);
        let mode = command & 7;
        let mut next = self.clone();
        let mut status = f.0[23];
        for (i, present) in attached.into_iter().enumerate() {
            if command & (16 >> i) == 0 {
                continue;
            }
            if !present || div < 2 || now < self.ready[i] {
                return Err("FMC SDRAM target, clock or command timing");
            }
            let tr = f.0[19 + i];
            let phase = self.phase[i];
            let (new, delay, state) = match mode {
                1 => (1, u64::from(cpu).div_ceil(10000), 0),
                2 if phase >= 1 => (
                    if phase == 4 { 4 } else { 2 },
                    ticks(1 + (f.0[19] >> 20 & 15)),
                    0,
                ),
                3 if phase >= 2 => (
                    phase.max(3),
                    ticks((1 + (command >> 5 & 15)) * (1 + (f.0[19] >> 12 & 15))),
                    0,
                ),
                4 if phase >= 3
                    && command >> 9 & 7 == 0
                    && command >> 13 & 7 == f.0[17 + i] >> 7 & 3
                    && command >> 13 & 7 != 0 =>
                {
                    (4, ticks(1 + (tr & 15)), 0)
                }
                5 if phase == 4 => (4, 0, 1),
                6 if phase == 4 => (4, 0, 2),
                0 if phase == 4 => (4, ticks(1 + (tr >> 4 & 15).max(tr >> 16 & 15)), 0),
                _ => return Err("FMC SDRAM command sequence or mode"),
            };
            next.phase[i] = new;
            next.ready[i] = now.saturating_add(delay);
            status = (status & !(6 << (i * 2))) | (state << (1 + i * 2));
        }
        f.0[21] = command;
        f.0[23] = status;
        *self = next;
        Ok(())
    }
}
