use super::*;
impl Cryp {
    pub fn clock(&mut self, now: u64, div: u64) {
        if div != self.divider {
            self.work = crypto::remaining(self.work, self.start, now, self.divider);
            self.start = now;
            self.divider = div
        }
    }
    pub fn deadline(&self) -> Option<u64> {
        crypto::deadline(self.work, self.start, self.divider)
    }
    pub fn valid(&self, now: u64, div: u64) -> bool {
        self.cr & !CONFIG == 0
            && (!self.reserved() || !self.enabled() && !self.busy())
            && self.mask <= 3
            && self.dma <= 3
            && self.final_blocks <= 2
            && matches!(self.authenticated_mode, 0 | GCM | CCM)
            && self.last_phase <= FINAL
            && self.input.len <= 8
            && self.output.len <= 8
            && self.divider == div
            && self.start <= now
            && (!self.busy()
                || self.work <= self.cycles() * crypto::UNIT
                    && self.output.len + self.outputs() <= 8
                    && crypto::remaining(self.work, self.start, now, div) > 0)
    }
    /// Tables 298–299 separate key preparation from the cost of a data block.
    fn cycles(&self) -> u64 {
        let aes = 14 + 2 * u64::from(self.size());
        match (self.mode(), self.phase()) {
            (0 | 1, _) => 48,
            (2 | 3, _) => 16,
            (PREPARE, _) | (CCM, INIT) => aes - 2,
            (GCM, INIT) => 2 * aes - 4,
            (GCM, HEADER) => 10,
            (CCM, PAYLOAD) => 2 * aes - 3,
            _ => aes,
        }
    }
    fn outputs(&self) -> usize {
        match (self.mode(), self.phase()) {
            (0..=3, _) => 2,
            (PREPARE, _) | (GCM | CCM, INIT | HEADER) => 0,
            _ => 4,
        }
    }
    pub(super) fn take_block(&mut self, n: usize, dt: u32) -> u128 {
        (0..n).fold(0, |x, _| {
            x << 32 | crypto::swap(dt, self.input.pop()) as u128
        })
    }
    pub(super) fn schedule(&mut self, now: u64) {
        if self.busy() || !self.enabled() || self.output.len + self.outputs() > 8 {
            return;
        }
        let mode = self.mode();
        let n = match (mode, self.phase()) {
            (PREPARE, _) | (GCM, INIT) => 0,
            (0..=3, _) => 2,
            _ => 4,
        };
        if self.input.len < n {
            return;
        }
        // H7 rev B and later: HAL writes B0, length and CTR0 as native register words.
        let dt = match (mode, self.phase()) {
            (CCM, INIT) | (GCM | CCM, FINAL) => 0,
            _ => self.datatype(),
        };
        self.block = self.take_block(n, dt);
        if mode >= GCM {
            self.last_phase = self.phase();
            if self.phase() == FINAL {
                self.swapped_final = self.datatype() != 0;
                self.final_blocks += 1
            }
        }
        self.start = now;
        self.work = self.cycles() * crypto::UNIT;
    }
    pub fn finish(&mut self, now: u64) {
        if !self.busy() {
            return;
        }
        self.work = 0;
        let y = self.process();
        for i in (0..self.outputs()).rev() {
            self.output.push((y >> (32 * i)) as u32)
        }
        if self.mode() == PREPARE || self.mode() >= GCM && self.phase() == INIT {
            self.cr &= !EN
        }
        self.schedule(now)
    }
}
