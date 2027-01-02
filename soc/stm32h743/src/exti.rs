//! RM0433 Rev 9 §20. Direct lines have CPU masks but no edge detector.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Exti {
    banks: [Bank; 3],
    previous: [u16; 11],
    event: bool,
}

#[derive(Clone, Default, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Bank {
    rising: u32,
    falling: u32,
    d3: [u32; 3],
    imr: u32,
    emr: u32,
    pending: u32,
}

pub const IRQS: [usize; 12] = [1, 137, 2, 3, 41, 6, 7, 8, 9, 10, 23, 40];

impl Default for Exti {
    fn default() -> Self {
        let mut banks = [Bank::default(), Bank::default(), Bank::default()];
        // RM0433 Rev 9 §§20.6.19, 22, 25 pp.785–788, including reserved ones.
        banks[0].imr = 0xffc0_0000;
        banks[1].imr = 0xfff5_ffff;
        banks[2].imr = 0x018b_ffff;
        Self {
            banks,
            previous: [0; 11],
            event: false,
        }
    }
}

impl Exti {
    fn decode(offset: u32) -> Option<(usize, usize)> {
        let (bank, reg) = if offset < 0x60 {
            (offset / 32, (offset % 32) / 4)
        } else if (0x80..0xac).contains(&offset) {
            ((offset - 128) / 16, 6 + offset % 16 / 4)
        } else {
            return None;
        };
        if (offset < 0x60 && reg >= 6) || reg > 8 || offset == 0x50 {
            return None;
        }
        Some((bank as usize, reg as usize))
    }
    pub fn read(&self, offset: u32) -> Option<u32> {
        let (i, reg) = Self::decode(offset)?;
        let b = &self.banks[i];
        Some(match reg {
            0 => b.rising,
            1 => b.falling,
            2 => 0,
            3..=5 => b.d3[reg - 3],
            6 => b.imr,
            7 => b.emr,
            _ => b.pending,
        })
    }
    pub(crate) fn write(&mut self, offset: u32, value: u32, lanes: u32) {
        let (i, reg) = Self::decode(offset).unwrap();
        let b = &mut self.banks[i];
        let configurable = [0x3fffff, 0xa0000, 0x740000][i];
        let cpu = [u32::MAX, 0xffffdfff, 0x1f5ffff][i];
        let d3 = [
            [0x238ffff, u32::MAX, 0xc0fc0],
            [0x3f020c, 0xc00f0, 0xfff],
            [0x1000000, 0, 0xc0000],
        ];
        let bits = value & lanes & configurable;
        let merge = |old, mask| mimop_stm32_common::ip::merge(old, value, lanes, mask);
        match reg {
            0 => b.rising = merge(b.rising, configurable),
            1 => b.falling = merge(b.falling, configurable),
            2 => {
                // RM0433 Rev 9 §§20.6.3, 9, 15 pp.776, 779–780, 783. SWIER self-clears.
                b.pending |= bits & b.imr;
                self.event |= bits & b.emr != 0;
            }
            3..=5 => b.d3[reg - 3] = merge(b.d3[reg - 3], d3[i][reg - 3]),
            6 => b.imr = merge(b.imr, cpu),
            7 => b.emr = merge(b.emr, cpu),
            _ => b.pending &= !bits,
        }
    }
    pub(crate) fn sample(&mut self, port: usize, levels: u16, mux: &[u32; 4]) -> u16 {
        // Keeping each port's baseline avoids a synthetic edge on an EXTICR change.
        let old = std::mem::replace(&mut self.previous[port], levels);
        let b = &mut self.banks[0];
        let mut edges = u32::from(old ^ levels)
            & ((u32::from(levels) & b.rising) | (!u32::from(levels) & b.falling));
        while edges != 0 {
            let line = edges.trailing_zeros() as usize;
            let bit = 1 << line;
            if (mux[line / 4] >> (4 * (line % 4))) & 15 == port as u32 {
                // RM0433 Rev 9 §20.3: CPUPR is the per-CPU pending latch behind the
                // CPUIMR gate (RM0399 has a separate C2PR behind C2IMR), unlike
                // the F4 EXTI where PR latches regardless of IMR.
                b.pending |= bit & b.imr;
                self.event |= bit & b.emr != 0;
            }
            edges &= !bit;
        }
        old ^ levels
    }
    /// Edges of the configurable lines that do not come from a pad.
    pub(crate) fn internal(&mut self, old: u32, new: u32) {
        let b = &mut self.banks[0];
        let edges = (old ^ new) & ((new & b.rising) | (old & b.falling));
        b.pending |= edges & b.imr;
        self.event |= edges & b.emr != 0;
    }
    pub(crate) fn take_event(&mut self) -> bool {
        std::mem::take(&mut self.event)
    }
    const fn mask(irq: usize) -> u32 {
        match irq {
            1 => 1 << 16,
            137 => 3 << 20,
            41 => 1 << 17,
            2 => 1 << 18,
            3 => 1 << 19,
            6..=10 => 1 << (irq - 6),
            23 => 0x3e0,
            40 => 0xfc00,
            _ => 0,
        }
    }
    fn asserted(&self) -> u32 {
        let b = &self.banks[0];
        b.pending & b.imr
    }
    pub fn irq(&self, irq: usize) -> bool {
        self.asserted() & Self::mask(irq) != 0
    }
    pub(crate) fn lines(&self) -> impl Iterator<Item = (usize, bool)> {
        const ROUTES: [(usize, u32); IRQS.len()] = {
            let mut routes = [(0, 0); IRQS.len()];
            let mut i = 0;
            while i < IRQS.len() {
                routes[i] = (IRQS[i], Exti::mask(IRQS[i]));
                i += 1;
            }
            routes
        };
        let active = self.asserted();
        ROUTES
            .into_iter()
            .map(move |(irq, mask)| (irq, active & mask != 0))
    }
}
