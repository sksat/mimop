//! DMAMUX register model (RM0444 DMAMUX chapter). Request IDs belong to the SoC.
use crate::ip::merge;

/// Register offsets.
pub mod reg {
    /// First request line configuration register.
    pub const CHANNEL_BASE: u32 = 0;
    /// Request line configuration stride.
    pub const CHANNEL_STRIDE: u32 = 4;
    /// Synchronization overrun status.
    pub const CSR: u32 = 0x80;
    /// Synchronization overrun clear.
    pub const CFR: u32 = 0x84;
    /// First request generator configuration register.
    pub const RG_BASE: u32 = 0x100;
    /// Generator overrun status.
    pub const RGSR: u32 = 0x140;
    /// Generator overrun clear.
    pub const RGCFR: u32 = 0x144;
}
use reg::*;
const ENABLE: u32 = 1 << 16;
fn quota(v: u32) -> u8 {
    ((v >> 19) & 31) as u8 + 1
}
const CHANNEL_MASK: u32 = 0x1fff_03ff;
const GENERATOR_MASK: u32 = 0x00ff_011f;

/// SoC integration: independent multiplexer register bank.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Dmamux<const CHANNELS: usize, const GENERATORS: usize> {
    channels: Vec<u32>,
    generators: Vec<u32>,
    quota: Vec<u8>,
    pending: Vec<u8>,
    csr: u32,
    rgsr: u32,
}
impl<const C: usize, const G: usize> Default for Dmamux<C, G> {
    fn default() -> Self {
        Self::new()
    }
}
impl<const C: usize, const G: usize> Dmamux<C, G> {
    /// Reset register values.
    pub fn new() -> Self {
        Self {
            channels: vec![0; C],
            generators: vec![0; G],
            quota: vec![0; C],
            pending: vec![0; G],
            csr: 0,
            rgsr: 0,
        }
    }
    /// Selected SoC request ID; zero disconnects the line.
    pub fn selected_request(&self, channel: usize) -> Option<u8> {
        self.channels
            .get(channel)
            .map(|v| *v as u8)
            .filter(|v| *v != 0)
    }
    /// True if a peripheral request may pass through this channel.
    pub fn open(&self, i: usize) -> bool {
        self.channels[i] & ENABLE == 0 || self.quota[i] != 0
    }
    /// Generator outputs occupy DMAREQ_ID 1 through G.
    pub fn generated(&self, id: u8) -> bool {
        self.pending
            .get(id.wrapping_sub(1) as usize)
            .is_some_and(|n| *n != 0)
    }
    /// Interrupt output after applying the individual overrun masks.
    pub fn irq(&self) -> bool {
        let enabled = |flags: u32, configs: &[u32]| {
            flags != 0
                && configs
                    .iter()
                    .enumerate()
                    .any(|(i, v)| flags & (1 << i) != 0 && v & 256 != 0)
        };
        enabled(self.csr, &self.channels) || enabled(self.rgsr, &self.generators)
    }
    /// A connected internal output must schedule transitions even without a bonded pad.
    pub fn listens(&self, sync: Option<u8>, trigger: Option<u8>) -> bool {
        self.channels
            .iter()
            .any(|v| v & ENABLE != 0 && Some((v >> 24) as u8) == sync)
            || self
                .generators
                .iter()
                .any(|v| v & ENABLE != 0 && Some((v & 31) as u8) == trigger)
    }
    /// Deliver one transition using the SoC's separate SYNC_ID and SIG_ID tables.
    pub fn edge(&mut self, sync: Option<u8>, trigger: Option<u8>, rising: bool) {
        let polarity = if rising { 1 << 17 } else { 1 << 18 };
        for (configs, counts, flags, input, shift) in [
            (&self.channels, &mut self.quota, &mut self.csr, sync, 24),
            (
                &self.generators,
                &mut self.pending,
                &mut self.rgsr,
                trigger,
                0,
            ),
        ] {
            let Some(id) = input else { continue };
            for (i, &v) in configs.iter().enumerate() {
                if v & ENABLE != 0 && v & polarity != 0 && (v >> shift) & 31 == u32::from(id) {
                    if counts[i] == 0 {
                        counts[i] = quota(v);
                    } else {
                        *flags |= 1 << i;
                    }
                }
            }
        }
    }
    /// Consume a request on DMA acknowledgement, never on a speculative poll.
    pub fn acknowledge(&mut self, i: usize) {
        let v = self.channels[i];
        let id = (v as u8).wrapping_sub(1) as usize;
        if let Some(n) = self.pending.get_mut(id) {
            *n = n.saturating_sub(1);
        }
        if v & (ENABLE | 512) == 0 {
            return;
        }
        if v & ENABLE == 0 && self.quota[i] == 0 {
            self.quota[i] = quota(v);
        }
        self.quota[i] = self.quota[i].saturating_sub(1);
        if self.quota[i] == 0 && v & 512 != 0 {
            let (sync, trigger) = match (C, i) {
                (16, 0..3) | (8, 0..6) => (Some(i as u8), Some(i as u8)),
                (8, 6) => (None, Some(6)),
                (7, 0..4) => (Some(16 + i as u8), Some(16 + i as u8)),
                _ => return,
            };
            self.edge(sync, trigger, true);
            self.edge(sync, trigger, false);
        }
    }
    /// Read an architected register.
    pub fn read(&self, offset: u32) -> u32 {
        match offset {
            CSR => self.csr,
            CFR | RGCFR => 0,
            RGSR => self.rgsr,
            RG_BASE..RGSR => self
                .generators
                .get(((offset - RG_BASE) / 4) as usize)
                .copied()
                .filter(|_| offset.is_multiple_of(4))
                .unwrap_or(0),
            0..CSR => self
                .channels
                .get((offset / 4) as usize)
                .copied()
                .filter(|_| offset.is_multiple_of(4))
                .unwrap_or(0),
            _ => 0,
        }
    }
    /// Software writable mask for a register.
    pub fn writable_mask(offset: u32) -> u32 {
        match offset {
            CFR => {
                if C >= 32 {
                    u32::MAX
                } else {
                    (1u32 << C) - 1
                }
            }
            RGCFR => {
                if G >= 32 {
                    u32::MAX
                } else {
                    (1u32 << G) - 1
                }
            }
            RG_BASE..RGSR if offset.is_multiple_of(4) && (offset - RG_BASE) / 4 < G as u32 => {
                GENERATOR_MASK
            }
            0..CSR if offset.is_multiple_of(4) && offset / 4 < C as u32 => CHANNEL_MASK,
            _ => 0,
        }
    }
    /// Update routing and clear the corresponding counter on reconfiguration.
    pub fn write(&mut self, offset: u32, value: u32, lanes: u32) -> Option<&'static str> {
        if offset == CFR {
            self.csr &= !(value & lanes);
            return None;
        }
        if offset == RGCFR {
            self.rgsr &= !(value & lanes);
            return None;
        }
        if offset < CSR && offset.is_multiple_of(4) {
            if let Some(v) = self.channels.get_mut((offset / 4) as usize) {
                let mask = if *v & (ENABLE | 512) != 0 {
                    CHANNEL_MASK & !(31 << 19)
                } else {
                    CHANNEL_MASK
                };
                let next = merge(*v, value, lanes, mask);
                if (*v ^ next) & !256 != 0 {
                    self.quota[offset as usize / 4] = 0;
                }
                *v = next;
            }
        } else if (RG_BASE..RGSR).contains(&offset)
            && offset.is_multiple_of(4)
            && let Some(v) = self.generators.get_mut(((offset - RG_BASE) / 4) as usize)
        {
            let mask = if *v & ENABLE != 0 {
                GENERATOR_MASK & !(31 << 19)
            } else {
                GENERATOR_MASK
            };
            let next = merge(*v, value, lanes, mask);
            if (*v ^ next) & !256 != 0 {
                self.pending[(offset - RG_BASE) as usize / 4] = 0;
            }
            *v = next;
        }
        None
    }
    /// Validate deserialized state.
    pub fn valid_saved_state(&self) -> bool {
        C <= 32
            && G <= 32
            && self.quota.len() == C
            && self.pending.len() == G
            && self.csr & !Self::writable_mask(CFR) == 0
            && self.rgsr & !Self::writable_mask(RGCFR) == 0
            && self
                .quota
                .iter()
                .zip(&self.channels)
                .chain(self.pending.iter().zip(&self.generators))
                .all(|(&n, &v)| n <= quota(v))
            && self.channels.len() == C
            && self.generators.len() == G
            && self.channels.iter().all(|v| v & !CHANNEL_MASK == 0)
            && self.generators.iter().all(|v| v & !GENERATOR_MASK == 0)
    }
}
impl<const C: usize, const G: usize> mimop::state::RestoreState for Dmamux<C, G> {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        if self.valid_saved_state() {
            Ok(())
        } else {
            Err(mimop::state::StateError::InvalidState(
                "Dmamux state".into(),
            ))
        }
    }
    fn rebuild_caches(&mut self) {}
}
