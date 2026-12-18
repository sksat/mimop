use super::{Phase, SpiNor};
use essiun_core::state::{RestoreState, StateError};

impl SpiNor {
    pub(crate) fn selected(&self) -> bool {
        self.selected
    }

    fn valid_phase(&self) -> bool {
        match self.phase {
            Phase::Command => self.command == 0,
            Phase::Address(bits, value) => {
                let width = match self.command {
                    0xbb | 0xeb => 32,
                    0x03 | 0x0b | 0x3b | 0x6b | 0x02 | 0x20 | 0x52 | 0xd8 | 0x90 | 0x5a => 24,
                    _ => return false,
                };
                (1..=width).contains(&bits) && value < 1u32 << (width - bits)
            }
            Phase::Dummy(bits) => {
                let max = match self.command {
                    0x0b | 0x5a => 8,
                    0x3b | 0xeb => 16,
                    0xab => 24,
                    0x4b | 0x6b => 32,
                    _ => return false,
                };
                (1..=max).contains(&bits)
            }
            Phase::Input => matches!(self.command, 0x01 | 0x02 | 0x31 | 0x11),
            Phase::Read => matches!(
                self.command,
                0x03 | 0x0b
                    | 0x3b
                    | 0x6b
                    | 0xbb
                    | 0xeb
                    | 0x05
                    | 0x35
                    | 0x15
                    | 0x9f
                    | 0x90
                    | 0x4b
                    | 0xab
                    | 0x5a
            ),
            Phase::Ignore => true,
        }
    }
}

impl RestoreState for SpiNor {
    fn validate_restored(&self) -> Result<(), StateError> {
        let valid = self.capacity != 0
            && self.capacity <= isize::MAX as usize
            && (self.address as usize) < self.capacity
            && self.address <= 0xff_ffff
            && self.valid_phase()
            && matches!(
                (self.continuous, self.continuous_lanes),
                (false, 0) | (true, 2 | 4)
            )
            && self.input_bits < 8
            && self.input < (1 << self.input_bits)
            && self.output_bits < 8
            && (matches!(self.phase, Phase::Command | Phase::Input) || self.input_bits == 0)
            && (matches!(self.phase, Phase::Read)
                || (self.output_bits == 0 && self.read_index == 0))
            && self.read_index < self.read_period()
            && (matches!(self.phase, Phase::Input) || self.write_count == 0)
            && self.write_count <= if self.command == 2 { 255 } else { 2 };
        if valid {
            Ok(())
        } else {
            Err(StateError::InvalidState("SPI NOR protocol".into()))
        }
    }
    fn rebuild_caches(&mut self) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_protocol_state() {
        let f = SpiNor::default();
        for bad in [
            SpiNor {
                capacity: 0,
                ..f.clone()
            },
            SpiNor {
                address: f.capacity as u32,
                ..f.clone()
            },
            SpiNor {
                command: 3,
                phase: Phase::Read,
                read_index: f.capacity,
                ..f.clone()
            },
            SpiNor {
                command: 2,
                phase: Phase::Input,
                write_count: 256,
                ..f.clone()
            },
            SpiNor {
                input_bits: 8,
                ..f.clone()
            },
            SpiNor {
                command: 3,
                phase: Phase::Read,
                output_bits: 8,
                ..f.clone()
            },
            SpiNor {
                command: 3,
                phase: Phase::Address(0, 0),
                ..f.clone()
            },
            SpiNor {
                command: 3,
                phase: Phase::Address(25, 0),
                ..f.clone()
            },
            SpiNor {
                command: 3,
                phase: Phase::Address(24, 1),
                ..f.clone()
            },
            SpiNor {
                command: 11,
                phase: Phase::Dummy(0),
                ..f.clone()
            },
            SpiNor {
                command: 11,
                phase: Phase::Dummy(9),
                ..f.clone()
            },
            SpiNor {
                phase: Phase::Input,
                ..f.clone()
            },
            SpiNor {
                continuous: true,
                continuous_lanes: 5,
                ..f.clone()
            },
        ] {
            assert!(bad.validate_restored().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn wrapped_transfers_remain_restorable() {
        let mut f = SpiNor {
            capacity: 256,
            ..Default::default()
        };
        let mut data = [255; 256];
        for cmd in [3, 2, 0xbb, 0xeb, 0x9f, 0x01] {
            f.set_selected(true, &mut data);
            for byte in [cmd, 255, 255, 255, 0]
                .into_iter()
                .chain(std::iter::repeat_n(0, 260))
            {
                for shift in (0..8).rev() {
                    f.shift((byte >> shift) & 1, 1, 1, Default::default(), &mut data);
                    f.validate_restored().unwrap();
                }
            }
            f.set_selected(false, &mut data);
        }
    }
}
