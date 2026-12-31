use super::*;

#[derive(Serialize, Deserialize, PartialEq)]
enum Phase {
    Idle,
    Gap,
    Clocking,
    Hold,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Control {
    csn: u32,
    dcx: u32,
    commands: u32,
    polarity: u32,
    duration: u32,
    sample_delay: u32,
    phase: Phase,
    earliest: u64,
}
impl Default for Control {
    fn default() -> Self {
        Self {
            csn: !0,
            dcx: !0,
            commands: 0,
            polarity: 0,
            duration: 2,
            sample_delay: 2,
            phase: Phase::Idle,
            earliest: 0,
        }
    }
}
impl Control {
    pub(super) fn valid(&self) -> bool {
        [self.csn, self.dcx]
            .into_iter()
            .all(|p| p < 48 || p >> 31 != 0)
            && self.commands < 16
            && self.duration < 256
            && self.polarity < 2
            && self.sample_delay < 8
    }
}
impl Master {
    /// PSEL.CSN and PSELDCX of SPIM3.
    pub fn control_pins(&self) -> [u32; 2] {
        [self.control.csn, self.control.dcx]
    }
    pub fn control_lines(&self) -> (u64, u64) {
        let mut mask = 0;
        let mut levels = 0;
        let ctl = &self.control;
        if self.mode == 7 {
            let selected = matches!(ctl.phase, Phase::Clocking | Phase::Hold);
            if self.control.csn < 48 {
                mask |= 1 << self.control.csn;
                if selected == (ctl.polarity == 1) {
                    levels |= 1 << self.control.csn
                }
            }
            if ctl.dcx < 48 {
                mask |= 1 << ctl.dcx;
                // SPIM.DCXCNT reserves 15 for command-only transactions.
                if !selected
                    || ctl.commands != 15
                        && self.tx.amount.max(self.rx.amount) >= ctl.commands as usize
                {
                    levels |= 1 << ctl.dcx
                }
            }
        }
        (mask, levels)
    }
    pub(super) fn control_access(&mut self, o: u32, w: Option<u32>) -> Option<u32> {
        let v = w.unwrap_or(0);
        let ctl = &mut self.control;
        match o {
            0x514 => psel(&mut ctl.csn, w, self.mode != 0),
            // IFTIMING.RXDELAY changes the sampling point within a stable bit.
            0x560 if v < 8 => reg(&mut ctl.sample_delay, w),
            0x564 if v < 256 => reg(&mut ctl.duration, w),
            0x568 if v < 2 => reg(&mut ctl.polarity, w),
            0x56c => psel(&mut ctl.dcx, w, self.mode != 0),
            0x570 if v < 16 => reg(&mut ctl.commands, w),
            _ => None,
        }
    }
    pub(super) fn clock_spi(&mut self, c: &Context) -> Option<()> {
        if self.control.csn < 48 && c.now < self.control.earliest {
            self.control.phase = Phase::Gap;
            self.due = Some(self.control.earliest);
        } else {
            self.control.phase = Phase::Clocking;
            let setup = if self.control.csn < 48 {
                self.control.duration
            } else {
                0
            };
            self.due = Some(c.now + setup as u64 + self.period()?);
        }
        Some(())
    }
    pub(super) fn finish_spi(&mut self, c: &mut Context) -> Option<()> {
        if self.control.csn < 48 && self.control.duration != 0 && self.control.phase != Phase::Hold
        {
            self.control.phase = Phase::Hold;
            self.due = Some(c.now + self.control.duration as u64);
            return Some(());
        }
        self.release_csn(c.now);
        self.active = false;
        self.emit(c, 0x118);
        if self.shorts & 0x20000 != 0 {
            self.start(c, false)?
        }
        Some(())
    }
    pub(super) fn release_csn(&mut self, now: u64) {
        if matches!(self.control.phase, Phase::Clocking | Phase::Hold) && self.control.csn < 48 {
            self.control.earliest = now + self.control.duration as u64;
        }
        self.control.phase = Phase::Idle;
    }
    pub(super) fn advance_spi(&mut self, c: &mut Context, peer: Option<Peer>) -> Option<()> {
        match self.control.phase {
            Phase::Gap => self.clock_spi(c),
            Phase::Hold => self.finish_spi(c),
            _ => self.shift(c, peer),
        }
    }
}
