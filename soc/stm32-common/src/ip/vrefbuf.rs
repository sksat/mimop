//! RM0444 §17, RM0351 §21 and RM0433 §27. Hold mode freezes both VRR and the pin voltage.
use mimop::time::Tick;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Vrefbuf {
    csr: u32,
    trim: u32,
    mv: u32,
    due: Option<Tick>,
}
impl Default for Vrefbuf {
    fn default() -> Self {
        Self {
            csr: 2,
            trim: 32,
            mv: 3300,
            due: None,
        }
    }
}
impl Vrefbuf {
    pub fn read(&self, off: u32) -> u32 {
        if off == 0 { self.csr } else { self.trim }
    }
    pub fn deadline(&self) -> Option<Tick> {
        self.due
    }
    pub fn millivolts(&self) -> u32 {
        self.mv
    }
    pub fn valid(&self, now: Tick, mask: u32) -> bool {
        self.trim < 64
            && self.csr & !(mask | 11) == 0
            && self.due.is_none_or(|t| t > now)
            && self.due.is_some() == (self.csr & 11 == 1)
            && matches!(self.mv, 0 | 1500 | 1800 | 2048 | 2500 | 3300)
    }
    pub fn sync(&mut self, now: Tick, scale: fn(u32) -> u32) {
        if self.due.is_some_and(|due| due <= now) {
            self.due = None;
            self.csr |= 8;
            self.mv = scale(self.csr);
        }
    }
    pub fn write(
        &mut self,
        off: u32,
        value: u32,
        lanes: u32,
        now: Tick,
        hz: u32,
        mask: u32,
        scale: fn(u32) -> u32,
    ) -> Result<(), &'static str> {
        self.sync(now, scale);
        if off == 4 {
            self.trim = super::merge(self.trim, value, lanes, 63);
            return Ok(());
        }
        let next = super::merge(self.csr, value, lanes, mask | 3);
        if scale(next) == 0 {
            return Err("unsupported VREFBUF scale");
        }
        if next == self.csr {
            return Ok(());
        }
        self.csr = next;
        self.due = None;
        match next & 3 {
            3 => {}
            1 => {
                self.csr &= !8;
                // Typical startup at the nominal capacitive load of each board.
                self.due = Some(Tick(now.0.saturating_add(u64::from(hz).div_ceil(2000))));
            }
            mode => {
                self.csr &= !8;
                self.mv = if mode == 2 { 3300 } else { 0 };
            }
        }
        Ok(())
    }
}
