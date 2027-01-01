//! Clock calibration on CAN. RM0433 §§56.4.6, 56.4.7 and 56.7.
use mimop::can::{Event, Kind};
use serde::{Deserialize, Serialize};

const SWR: u32 = 1 << 31;
const BCC: u32 = 1 << 6;
const CWE: u32 = 1;
const CSC: u32 = 2;
const NOT_CALIBRATED: u32 = 0;
const BASIC: u32 = 1;
const PRECISION: u32 = 2;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Ccu {
    ccfg: u32,
    /// RM0433 §56.4.6 asks software to write CCFG first. HAL, Embassy and the `fdcan` crate
    /// leave it alone unless they use the unit, and FDCAN then runs from the kernel clock, so
    /// the unit passes that clock on until the first write.
    configured: bool,
    state: u32,
    /// The shortest time between two falling edges, in kernel cycles.
    shortest: Option<u64>,
    ocpc: u32,
    tqc: u32,
    wdc: u32,
    watchdog: Option<u64>,
    ir: u32,
    ie: u32,
    started: bool,
}
impl Default for Ccu {
    fn default() -> Self {
        Self {
            ccfg: 4,
            configured: false,
            state: NOT_CALIBRATED,
            shortest: None,
            ocpc: 0x3ffff,
            tqc: 0x80,
            wdc: 0,
            watchdog: None,
            ir: 0,
            ie: 0,
            started: false,
        }
    }
}
impl Ccu {
    pub(super) fn valid(&self) -> bool {
        self.state <= PRECISION && self.ocpc > 0 && self.shortest != Some(0)
    }
    fn calibrates(&self) -> bool {
        self.configured && self.ccfg & BCC == 0
    }
    pub(super) fn irq(&self) -> bool {
        self.ir & self.ie != 0
    }
    /// Kernel cycles per time quantum as a fraction, or `None` before the first measurement.
    pub(super) fn quantum(&self) -> Option<(u64, u64)> {
        if !self.calibrates() {
            return Some(match u64::from(self.ccfg >> 16 & 15) {
                0 => (1, 1),
                n => (2 * n, 1),
            });
        }
        let quanta = self.quanta();
        if self.state == PRECISION {
            return Some((self.ocpc.into(), self.field() * quanta));
        }
        self.shortest.map(|cycles| (cycles, 2 * quanta))
    }
    /// The controllers neither send nor count errors before the precision calibration.
    pub(super) fn restricted(&self) -> Option<bool> {
        self.calibrates().then_some(self.state != PRECISION)
    }
    fn quanta(&self) -> u64 {
        (self.ccfg & 31).clamp(4, 25).into()
    }
    fn field(&self) -> u64 {
        if self.ccfg & 128 != 0 { 64 } else { 32 }
    }
    fn change(&mut self, state: u32) {
        if self.state != state {
            self.state = state;
            self.ir |= CSC;
        }
    }
    fn forget(&mut self) {
        self.change(NOT_CALIBRATED);
        self.shortest = None;
        self.watchdog = None;
    }
    pub(super) fn access(
        &mut self,
        o: u32,
        write: Option<u32>,
        open: bool,
    ) -> Result<u32, &'static str> {
        Ok(match (o, write) {
            (0, _) => 0x1114_1218,
            (4, Some(v)) => {
                if open {
                    self.ccfg = v & 0xf_ffdf;
                    self.configured = true;
                    if v & SWR != 0 || !self.calibrates() {
                        self.forget()
                    }
                }
                0
            }
            (4, None) => self.ccfg,
            (8, _) => self.state << 30 | self.tqc << 18 | self.ocpc,
            (12, Some(v)) => {
                if open {
                    self.wdc = v & 0xffff
                }
                0
            }
            (12, None) => self.wdc,
            (16, Some(v)) => {
                self.ir &= !v;
                0
            }
            (16, None) => self.ir,
            (20, Some(v)) => {
                self.ie = v & 3;
                0
            }
            (20, None) => self.ie,
            _ => return Err("reserved FDCAN CCU register"),
        })
    }
    /// The value of the watchdog counter at `now`, which counts CAN bit times.
    pub(super) fn watchdog(&self, now: u64) -> u32 {
        match (self.watchdog, self.bit()) {
            (Some(at), Some(bit)) => (at.saturating_sub(now).div_ceil(bit)) as u32 & 0xffff,
            _ => 0,
        }
    }
    fn bit(&self) -> Option<u64> {
        let (n, d) = self.quantum()?;
        Some((n * self.quanta() / d).max(1))
    }
    fn restart(&mut self, now: u64) {
        self.watchdog = self
            .bit()
            .filter(|_| self.wdc != 0)
            .map(|bit| now + bit * u64::from(self.wdc));
    }
    /// The unit calibrates only while the protocol engine of FDCAN1 runs.
    pub(super) fn follow(&mut self, started: bool) {
        if self.started && !started && self.calibrates() {
            self.forget();
        }
        self.started = started;
    }
    pub(super) fn due(&self) -> Option<u64> {
        self.watchdog
    }
    /// Whether the watchdog expired and changed the state.
    pub(super) fn expire(&mut self, now: u64) -> bool {
        if self.watchdog.is_none_or(|at| at > now) {
            return false;
        }
        self.ir |= CWE;
        match self.state {
            PRECISION => {
                self.change(BASIC);
                self.restart(now);
            }
            _ => self.forget(),
        }
        true
    }
    /// Measure a frame on the pins of FDCAN1. `quartz` tells whether its acceptance filter
    /// stored the frame in an Rx buffer. Returns whether the calibration changed.
    pub(super) fn event(&mut self, e: &Event, quartz: bool) -> bool {
        if !self.calibrates() || !self.started || e.kind == Kind::Start {
            return false;
        }
        let wave = e.waveform();
        let total: u64 = wave.iter().map(|(length, _)| length).sum();
        let scale = |t: u64| (t as u128 * (e.end - e.start) as u128 / total as u128) as u64;
        let mut last = None;
        let mut at = 0;
        let mut previous = true;
        let minimum = u64::from(self.ccfg >> 8 & 255) * 32;
        let waiting = self.shortest.is_none();
        for &(length, level) in &wave {
            if previous && !level {
                let distance = last.replace(at).map(|from| scale(at - from));
                if let Some(d) = distance.filter(|&d| d >= minimum.max(1)) {
                    self.shortest = Some(self.shortest.map_or(d, |s| s.min(d)));
                }
            }
            previous = level;
            at += length;
        }
        if e.kind == Kind::Delivered && !waiting {
            let field = self.field();
            // RM0433 §56.4.6: a field of 32 or 64 bits needs 2 or 6 bytes of data.
            let long = e.frame.data.len() as u64 >= field / 8 - 2;
            if quartz && long && self.state != NOT_CALIBRATED {
                self.ocpc = (scale(e.timing.bit * field).max(1) as u32).min(0x3ffff);
                self.tqc = (field * self.quanta()) as u32;
                self.change(PRECISION);
                self.restart(e.end);
            } else if self.state == NOT_CALIBRATED {
                self.change(BASIC);
                self.restart(e.end);
            }
        } else if self.watchdog.is_none() {
            self.restart(e.end);
        }
        true
    }
}
