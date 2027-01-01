mod bmc;
pub(super) const GATE: u32 = 1 << 17;
#[derive(Default, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct Pd {
    pub(super) reset: bool,
    pub(super) mv: [u32; 2],
    pub(super) ports: [u8; 2],
    engine: Engine,
    filter: [Option<(u64, u32)>; 2],
}

impl Pd {
    fn port(&self, i: usize) -> u32 {
        let cfg = self.ports[i];
        let threshold = [0, 0, 220, 430, 550, 660, 960, 1230][usize::from(cfg >> 5)];
        u32::from(cfg) | 2 | u32::from(self.mv[i] >= threshold)
    }
    pub(super) fn port_access(
        &mut self,
        offset: u32,
        n: usize,
        w: Option<u32>,
    ) -> Result<u32, String> {
        let (first, count) = match (offset, n) {
            (12, 4) => (0, 2),
            (12, 2) => (0, 1),
            (14, 2) => (1, 1),
            _ => return Err(format!("unsupported USBPD offset {offset:#x}/{n}")),
        };
        if let Some(v) = w {
            let mut ports = self.ports;
            for j in 0..count {
                let cfg = (v >> (j * 16)) & 0xffff;
                if cfg & !0xff != 0 || cfg >> 5 == 1 {
                    return Err(format!("reserved USBPD CC configuration {cfg:#x}"));
                }
                ports[first + j] = cfg as u8 & !3;
            }
            self.ports = ports;
        }
        Ok(if count == 2 {
            self.port(0) | (self.port(1) << 16)
        } else {
            self.port(first)
        })
    }
}
impl crate::System {
    /// Supply the resolved CC1 or CC2 voltage at the comparator.
    pub fn set_cc_mv(&mut self, cc: u8, mv: u32) -> Result<(), String> {
        let i = usize::from(cc.wrapping_sub(1));
        if i >= 2 {
            return Err("expected CC1 or CC2".into());
        }
        let p = &mut self.bus.pd;
        if p.engine.config & 1 != 0 && self.bus.ahb & GATE != 0 {
            let end = self.bus.cycles.saturating_add(2);
            p.filter[i] = if p.mv[i] == mv { None } else { Some((end, mv)) };
            self.bus.external_change(&mut self.hart.pfic);
            return Ok(());
        }
        let old = p.port(i) & 1;
        p.mv[i] = mv;
        let cfg = p.engine.config;
        if self.bus.ahb & GATE != 0
            && cfg & 1024 != 0
            && p.engine.cc() == i
            && old != p.port(i) & 1
            && p.port(i) & 1 == (cfg >> 5) & 1
        {
            self.bus.exti.pd_resume();
            self.bus.external_change(&mut self.hart.pfic);
        }
        Ok(())
    }
    /// Selected source current for an external Type-C termination model.
    pub fn cc_pullup_ua(&self, cc: u8) -> Option<u16> {
        let cfg = *self.bus.pd.ports.get(usize::from(cc.wrapping_sub(1)))?;
        Some([0, 330, 180, 80][usize::from(cfg >> 2 & 3)])
    }
    pub fn cc_low_voltage_drive(&self, cc: u8) -> Option<bool> {
        self.bus
            .pd
            .ports
            .get(usize::from(cc.wrapping_sub(1)))
            .map(|v| v & 16 != 0)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Engine {
    config: u32,
    control: u32,
    dma: u16,
    status: u8,
    data: u8,
    count: u16,
    due: u64,
    rx_bit: u64,
    start: u64,
    incoming: Option<(u8, Vec<u8>)>,
    outgoing: Vec<bool>,
    sent: [std::collections::VecDeque<Vec<bool>>; 2],
}
impl Default for Engine {
    fn default() -> Self {
        Self {
            config: 2,
            control: 0,
            dma: 0,
            status: 0,
            data: 0,
            count: 0,
            due: u64::MAX,
            rx_bit: 0,
            start: 0,
            incoming: None,
            outgoing: vec![],
            sent: Default::default(),
        }
    }
}
impl Pd {
    pub(super) fn clear(&mut self) {
        self.filter = [None; 2];
        self.ports = [0; 2];
        self.engine = Engine::default();
    }
    pub(super) fn due(&self) -> u64 {
        self.filter
            .iter()
            .flatten()
            .fold(self.engine.due, |due, (t, _)| due.min(*t))
    }
    pub(super) fn sample_cc(&mut self, now: u64) -> bool {
        let i = self.engine.cc();
        let old = self.port(i) & 1;
        for j in 0..2 {
            if let Some((end, mv)) = self.filter[j]
                && end <= now
            {
                self.mv[j] = mv;
                self.filter[j] = None;
            }
        }
        self.engine.config & 1024 != 0
            && self.port(i) & 1 != old
            && self.port(i) & 1 == (self.engine.config >> 5) & 1
    }
    pub(super) fn valid(&self) -> bool {
        let e = &self.engine;
        e.count <= 510
            && e.rx_bit <= 5189
            && e.dma & 3 == 0
            && e.config & !0x01fffc3f == 0
            && e.incoming
                .as_ref()
                .is_none_or(|(_, bytes)| bytes.len() <= 510 && usize::from(e.count) <= bytes.len())
            && (e.due != u64::MAX) == (e.incoming.is_some() || !e.outgoing.is_empty())
    }
    pub(super) fn irq(&self) -> bool {
        self.engine.status & (self.engine.config >> 8) as u8 & 0xf8 != 0
    }
    pub(super) fn access(
        &mut self,
        offset: u32,
        n: usize,
        w: Option<u32>,
        cycles: u64,
        ram: &[u8],
    ) -> Result<u32, String> {
        if (12..16).contains(&offset) {
            return self.port_access(offset, n, w);
        }
        if !matches!(
            (offset, n),
            (0 | 4 | 8 | 16, 2 | 4) | (2 | 6 | 10, 2) | (4 | 5 | 8 | 9, 1)
        ) {
            return Err(format!("unsupported USBPD offset {offset:#x}/{n}"));
        }
        let e = &mut self.engine;
        let shift = (offset % 4) * 8;
        let mask = (u32::MAX >> (32 - n * 8)) << shift;
        let reg = offset & !3;
        let old = match reg {
            0 => e.config,
            4 => {
                e.control
                    | if !e.outgoing.is_empty() {
                        let bit = cycles.saturating_sub(e.start) / (2 * e.period());
                        64 | if bit >= 84 && (bit - 84) % 10 >= 5 {
                            128
                        } else {
                            0
                        }
                    } else if let Some((sel, bytes)) = &e.incoming {
                        let bit = e.rx_bit;
                        if bit < 64 {
                            0
                        } else if bit < 84 {
                            if sel & 1 != 0 { 8 } else { 4 }
                        } else if bit == 84 {
                            12
                        } else if e.count as usize == bytes.len() {
                            24
                        } else {
                            28 | if (bit - 84) % 10 >= 5 { 128 } else { 0 }
                                | if e.count != 0 { 32 } else { 0 }
                        }
                    } else {
                        0
                    }
            }
            8 => u32::from(e.data) | (u32::from(e.status) << 8) | (u32::from(e.count) << 16),
            _ => e.dma as u32,
        };
        let Some(v) = w else {
            return Ok((old & mask) >> shift);
        };
        let value = (old & !mask) | (v << shift);
        match reg {
            0 if value & !0x01fffc3f == 0 => {
                if e.due != u64::MAX && (e.config ^ value) & 0xffff000c != 0 {
                    return Err("PD configuration changed during frame".into());
                }
                if value & 1 == 0 {
                    for (mv, filter) in self.mv.iter_mut().zip(&mut self.filter) {
                        if let Some((_, v)) = filter.take() {
                            *mv = v;
                        }
                    }
                }
                e.config = value;
                if value & 2 != 0 {
                    e.status = 0
                }
            }
            4 if value & 0xfe000200 == 0 => {
                let ctl = value & !0xfc;
                if ctl & 2 == 0 {
                    e.incoming = None;
                    e.outgoing.clear();
                    e.due = u64::MAX;
                } else if e.control & 2 == 0 {
                    if e.config & 10 != 8 {
                        return Err("USB PD requires DMA and cleared ALL_CLR".into());
                    }
                    e.count = 0;
                    if ctl & 1 != 0 {
                        let start = e.dma as usize;
                        let len = (ctl >> 16) as usize;
                        if len > 510 {
                            return Err("PD packet exceeds 510 bytes".into());
                        }
                        if let Some(bytes) = ram.get(start..start + len) {
                            e.start = cycles;
                            e.outgoing = bmc::encode((ctl >> 8) as u8, bytes)?;
                            e.due = cycles.saturating_add(e.outgoing.len() as u64 * e.period());
                        } else {
                            e.status |= 4;
                        }
                    }
                } else if ctl != e.control {
                    return Err("PD control changed during frame".into());
                }
                e.control = ctl;
            }
            8 if mask & 0xff00 != 0 => e.status &= !((value >> 8) as u8 & 0xfc),
            16 if value & 3 == 0 && e.due == u64::MAX => e.dma = value as u16,
            _ => return Err(format!("unsupported USBPD +{offset:#x} value {v:#x}")),
        }
        Ok(0)
    }
    pub(super) fn event(&mut self, now: u64, ram: &mut [u8]) -> bool {
        let e = &mut self.engine;
        if now < e.due {
            return false;
        }
        e.due = u64::MAX;
        if let Some((sel, bytes)) = &e.incoming {
            e.rx_bit += 1;
            e.status |= 8;
            if e.rx_bit < 84
                || !(e.rx_bit - 84).is_multiple_of(10) && (e.count as usize) != bytes.len()
                || e.rx_bit > 84 && e.count as usize == bytes.len() && (e.rx_bit - 84) % 10 < 5
            {
                e.due = e.start.saturating_add(e.rx_time(e.rx_bit + 1));
                return false;
            }
            let aux = match sel {
                0 => 1,
                0x50 | 0xa9 => 2,
                _ => 3,
            };
            e.status = (e.status & !3) | aux;
            if sel & 1 != 0 {
                e.status |= 64;
                let reset = e.config & 16 != 0 && (*sel == 0xa9 || e.config & 0x4000 != 0);
                e.incoming = None;
                e.control &= !2;
                return reset;
            }
            if e.rx_bit == 84 {
                e.status |= 24;
                e.due = e.start.saturating_add(e.rx_time(e.rx_bit + 1));
                return false;
            }
            if let Some(&byte) = bytes.get(e.count as usize) {
                if let Some(dst) = ram.get_mut(e.dma as usize + e.count as usize) {
                    *dst = byte;
                    e.data = byte;
                    e.count += 1;
                    e.status |= 24;
                    e.due = e.start.saturating_add(e.rx_time(e.rx_bit + 1));
                    return false;
                }
                e.status |= 4;
            } else {
                e.status |= 32
            }
            e.incoming = None;
        } else {
            let cc = e.cc();
            e.sent[cc].push_back(std::mem::take(&mut e.outgoing));
            e.status |= 128;
        }
        e.control &= !2;
        false
    }
}
impl Engine {
    fn cc(&self) -> usize {
        (self.config as usize >> 2) & 1
    }
    fn period(&self) -> u64 {
        u64::from(self.config >> 16) + 1
    }
    fn rx_time(&self, bits: u64) -> u64 {
        (bits * 4 * self.period()).div_ceil(3)
    }
}
impl crate::System {
    /// Take a completed transmission as two line levels per BMC bit.
    pub fn take_pd_bmc(&mut self, cc: u8) -> Option<Vec<bool>> {
        self.bus
            .pd
            .engine
            .sent
            .get_mut(usize::from(cc.checked_sub(1)?))?
            .pop_front()
    }
    /// Present a complete partner frame, from preamble through EOP or reset.
    pub fn receive_pd_bmc(&mut self, cc: u8, levels: &[bool]) -> Result<(), String> {
        let e = &mut self.bus.pd.engine;
        if self.bus.ahb & GATE == 0
            || e.control & 3 != 2
            || e.cc() + 1 != cc as usize
            || e.incoming.is_some()
        {
            return Err("USB PD receiver not listening on selected CC".into());
        }
        let frame = bmc::decode(levels)?;
        e.start = self.bus.cycles;
        e.due = e.start.saturating_add(e.rx_time(1));
        e.rx_bit = 0;
        e.incoming = Some(frame);
        self.bus.due = self.bus.due.min(e.due);
        Ok(())
    }
}

// RM §§21.2.1, 21.2.6 and 21.2.11. One encoded nibble precedes byte DMA.
#[test]
fn bmc_half_byte() {
    let mut p = Pd::default();
    let mut ram = [0u8; 8];
    p.engine.config = 8 | (119 << 16);
    p.engine.incoming = Some((0, vec![42]));
    p.engine.due = 160;
    for bit in 1..=94 {
        assert_eq!(p.due(), bit * 160);
        p.event(p.due(), &mut ram);
        assert_ne!(p.engine.status & 8, 0);
        p.engine.status &= !8;
        if bit == 89 {
            assert_eq!(ram[0], 0);
            assert_ne!(p.access(4, 1, None, bit * 160, &ram).unwrap() & 128, 0);
        }
    }
    assert_eq!(ram[0], 42);
}
