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
const CHANNEL_MASK: u32 = 0x1fff_03ff;
const GENERATOR_MASK: u32 = 0x00ff_011f;

/// SoC integration: independent multiplexer register bank.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Dmamux<const CHANNELS: usize, const GENERATORS: usize> {
    channels: Vec<u32>,
    generators: Vec<u32>,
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
    /// Write a register; enabling a feature outside pass-through returns its diagnostic.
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
                *v = merge(*v, value, lanes, CHANNEL_MASK);
                // RM0444 DMAMUX: EGE events feed request-generator or synchronization
                // inputs on G0; those consumers already halt as unsupported when enabled.
                if *v & (1 << 16) != 0 {
                    return Some("DMAMUX synchronization");
                }
            }
        } else if (RG_BASE..RGSR).contains(&offset)
            && offset.is_multiple_of(4)
            && let Some(v) = self.generators.get_mut(((offset - RG_BASE) / 4) as usize)
        {
            *v = merge(*v, value, lanes, GENERATOR_MASK);
            if *v & (1 << 16) != 0 {
                return Some("DMAMUX request generator");
            }
        }
        None
    }
    /// Validate deserialized state.
    pub fn valid_saved_state(&self) -> bool {
        C <= 32
            && G <= 32
            && self.channels.len() == C
            && self.generators.len() == G
            && self.channels.iter().all(|v| v & !CHANNEL_MASK == 0)
            && self.generators.iter().all(|v| v & !GENERATOR_MASK == 0)
    }
}
impl<const C: usize, const G: usize> mimop_core::state::RestoreState for Dmamux<C, G> {
    fn validate_restored(&self) -> Result<(), mimop_core::state::StateError> {
        if self.valid_saved_state() {
            Ok(())
        } else {
            Err(mimop_core::state::StateError::InvalidState(
                "Dmamux state".into(),
            ))
        }
    }
    fn rebuild_caches(&mut self) {}
}
