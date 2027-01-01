//! H753 AHB2 security engines share one scheduler entry.
use super::*;
use mimop_stm32_common::ip::{
    cryp::Cryp,
    dma::{Stream, bit},
    hash::Hash,
};
pub(super) const HASH_BASE: u32 = 0x4802_1400;
pub(super) const CRYP_BASE: u32 = 0x4802_1000;
pub(super) const HASH: u32 = 1 << 5;
pub(super) const CRYP: u32 = 1 << 4;
#[derive(Default, Debug, Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct Security {
    pub(super) hash: Hash,
    pub(super) cryp: Cryp,
    #[serde(skip)]
    pub(super) due: Option<Tick>,
    #[serde(skip)]
    pub(super) lines_dirty: bool,
}
impl Stm32h743Bus {
    pub(super) fn read_security(&mut self, bit: u32, offset: u32) -> u32 {
        let s = self.security.as_mut().unwrap();
        let (value, changed) = if bit == HASH {
            (s.hash.read(offset), matches!(offset,12..=28|784..=812))
        } else {
            (s.cryp.read_at(offset, self.now.0), matches!(offset, 8 | 12))
        };
        if changed {
            self.security_changed();
            self.service_dma()
        }
        value
    }
    pub(super) fn write_security(
        &mut self,
        bit: u32,
        offset: u32,
        value: u32,
    ) -> Result<(), &'static str> {
        let s = self.security.as_mut().unwrap();
        let result = if bit == HASH {
            s.hash.write_at(offset, value, self.now.0)
        } else {
            s.cryp.write_at(offset, value, self.now.0)
        };
        // A rejected DIN write cannot consume a circular DMA request.
        if result.is_err() && self.dma_servicing && bit == CRYP {
            s.cryp.stop_input_dma();
        }
        self.security_changed();
        if result.is_ok() {
            self.service_dma()
        }
        result
    }
    pub(super) fn security_div(&self, bit: u32) -> u64 {
        match self.power {
            PowerState::Run => self.rcc.security_div(bit, false),
            PowerState::Sleep => self.rcc.security_div(bit, true),
            _ => 0,
        }
    }
    pub(crate) fn clocks_change_in_sleep(&self) -> bool {
        self.adc_changes_in_sleep()
            || self.rcc.eth_changes_in_sleep()
            || self.rcc.qspi_changes_in_sleep()
            || self.rcc.link_enabled(fdcan::GATE) && !self.rcc.sleep_gate(fdcan::GATE)
            || self.security.is_some()
                && [HASH, CRYP]
                    .into_iter()
                    .any(|b| self.rcc.security_div(b, false) != self.rcc.security_div(b, true))
    }
    pub(super) fn security_line(&self, irq: usize) -> bool {
        self.security.as_ref().is_some_and(|s| match irq {
            79 => s.cryp.irq() && self.security_div(CRYP) != 0,
            80 => s.hash.irq() && self.security_div(HASH) != 0,
            _ => false,
        })
    }
    pub(crate) fn refresh_security(&mut self) {
        if self.security.is_none() {
            return;
        }
        let h = self.security_div(HASH);
        let c = self.security_div(CRYP);
        let s = self.security.as_mut().unwrap();
        if self.rcc.security_reset(HASH) {
            s.hash = Default::default()
        }
        if self.rcc.security_reset(CRYP) {
            s.cryp = Default::default()
        }
        s.hash.clock(self.now.0, h);
        s.cryp.clock(self.now.0, c);
        self.security_changed()
    }
    pub(super) fn finish_security(&mut self, now: Tick) {
        let s = self.security.as_mut().unwrap();
        if s.hash.deadline().is_some_and(|t| t <= now.0) {
            s.hash.finish()
        }
        while let Some(t) = s.cryp.deadline().filter(|&t| t <= now.0) {
            s.cryp.finish(t)
        }
    }
    pub(super) fn security_changed(&mut self) {
        if let Some(s) = &mut self.security {
            let due = s
                .hash
                .deadline()
                .into_iter()
                .chain(s.cryp.deadline())
                .min()
                .map(Tick);
            let moved = due != s.due;
            s.due = due;
            s.lines_dirty = true;
            if moved {
                self.refresh_link_deadline();
                self.deadline.set(None)
            }
            self.lines_dirty = true;
            self.links_dirty = true;
        }
    }
    pub(super) fn security_request(
        &self,
        id: u8,
        dir: u32,
        stream: &Stream,
    ) -> Option<(u32, bool)> {
        let s = self.security.as_ref()?;
        // ES0392 §2.2.28: ideal AHB transfers without input corruption.
        if id == 78 && dir == 1 {
            return Some((
                HASH_BASE + 4,
                self.security_div(HASH) != 0 && s.hash.request(),
            ));
        }
        if stream.peripheral_size() != Some(4) {
            return None;
        }
        let input = match (id, dir) {
            (76, 1) => true,
            (77, 0) => false,
            _ => return None,
        };
        // Zero-time DMA rechecks the request after each word of an INCR4.
        let words = if stream.cr & bit::CR_PBURST == 0 {
            1
        } else {
            1 + stream.ndtr.wrapping_sub(1) as usize % 4
        };
        Some((
            CRYP_BASE + if input { 8 } else { 12 },
            self.security_div(CRYP) != 0 && s.cryp.request(input, words),
        ))
    }
}
