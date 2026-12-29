use super::{execute::PioFifo, instruction::*};

#[derive(Default, Clone, Debug, serde::Serialize, serde::Deserialize)]
/// Saved V1 block configuration.
pub struct Extension {
    /// First system GPIO visible to this block.
    pub(super) gpiobase: u8,
    /// Configuration indexed by state machine.
    pub(super) sm: [SmExtension; 4],
}
#[derive(Default, Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
/// Saved V1 input, status and storage settings.
pub struct SmExtension {
    /// Number of visible input pins, with zero selecting all 32.
    pub(super) in_count: u8,
    /// Select IRQ flags for MOV STATUS.
    pub(super) status_irq: bool,
    /// Allow writes from ISR to RX storage.
    pub(super) put: bool,
    /// Allow reads from RX storage to OSR.
    pub(super) get: bool,
}

impl SmExtension {
    /// Check FIFO indices and depths against the selected storage mode.
    pub(super) fn valid(&self, f: &PioFifo) -> bool {
        let depths = (f.tx_depth_config(), f.rx_depth_config());
        self.in_count < 32
            && f.valid_indices()
            && if self.put || self.get {
                depths == (4, 0)
            } else {
                matches!(depths, (4, 4) | (0, 8) | (8, 0) | (0, 0))
            }
    }
}

/// Immutable IRQ inputs and deferred updates for one block cycle.
pub struct Sample {
    flags: u32,
    /// Packed set and clear masks in local, previous and next order.
    pub(super) effects: u64,
    sm: SmExtension,
}
impl Sample {
    /// Start a cycle with no pending updates.
    pub(super) fn new(flags: u32) -> Self {
        Self {
            flags,
            effects: 0,
            sm: SmExtension::default(),
        }
    }
}
impl super::irq::IrqPort for Sample {
    const V1: bool = true;
    /// Decode instructions specific to V1.
    fn configure(&mut self, sm: SmExtension) {
        self.sm = sm;
    }
    /// Encode the random access modes for SHIFTCTRL.
    fn config(&self) -> SmExtension {
        self.sm
    }
    /// Flush FIFO pointers on mode changes while preserving storage.
    fn raised(&self, i: u8) -> bool {
        i < 24 && self.flags & (1 << i) != 0
    }
    fn set(&mut self, i: u8) {
        self.effects |= 1 << i;
    }
    fn clear(&mut self, i: u8) {
        self.effects |= 1 << (24 + i);
    }
}

pub(super) fn opcode(raw: u16) -> Option<Opcode> {
    let bits = raw as u8;
    let index = bits & 31;
    match raw & 0xe0ff {
        0x2060..=0x2063 | 0x20e0..=0x20e3 => Some(Opcode::Wait {
            polarity: bits & 128 != 0,
            source: WaitSource::JmpPin,
            index,
            relative: false,
        }),
        0x8010 | 0x8090 | 0x8018..=0x801b | 0x8098..=0x809b => Some(Opcode::RxMove {
            get: bits & 128 != 0,
            index: (bits & 8 != 0).then_some(bits & 3),
        }),
        0xa060..=0xa07f => Some(Opcode::Mov {
            destination: MovDestination::PinDirs,
            op: mov_op_from_u8(bits >> 3 & 3)?,
            source: mov_source_from_u8(bits & 7)?,
        }),
        0x2040..=0x205f | 0x20c0..=0x20df | 0xc000..=0xc07f if index & 8 != 0 => {
            let index = (bits & 7) + if index & 16 == 0 { 8 } else { 16 };
            if raw & 0xe000 == 0x2000 {
                Some(Opcode::Wait {
                    polarity: bits & 128 != 0,
                    source: WaitSource::Irq,
                    index,
                    relative: false,
                })
            } else {
                Some(Opcode::Irq {
                    clear: bits & 64 != 0,
                    wait: bits & 32 != 0,
                    index,
                    relative: false,
                })
            }
        }
        _ => None,
    }
}
impl SmExtension {
    pub(super) fn storage_bits(&self) -> u32 {
        (u32::from(self.put) << 15) | (u32::from(self.get) << 14)
    }
    pub(super) fn join(&mut self, fifo: &mut PioFifo, value: u32) {
        let changed = self.storage_bits() != value & 0xc000;
        self.put = value & 0x8000 != 0;
        self.get = value & 0x4000 != 0;
        let (tx, rx) = if self.put || self.get {
            (4, 0)
        } else {
            match value >> 30 {
                1 => (8, 0),
                2 => (0, 8),
                3 => (0, 0),
                _ => (4, 4),
            }
        };
        if changed || (fifo.tx_depth_config(), fifo.rx_depth_config()) != (tx, rx) {
            fifo.reset_depths(tx, rx);
        }
    }
}
