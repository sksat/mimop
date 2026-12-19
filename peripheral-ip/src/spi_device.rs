//! Frame-level SPI peers. Values use wire order, most significant bit first.
use crate::spi_nor::{LineLevels, SpiNor};
use essiun_core::state::{RestoreState, StateError};
use serde::{Deserialize, Serialize};

pub trait SpiDevice {
    fn select(&mut self, selected: bool);
    /// Exchange the low 1..=16 bits, simultaneously in both directions.
    /// A 17..=32-bit SPI frame reaches device models as two exchanges in
    /// wire order, first the leading 1..=16 bits, then the final 16 bits.
    fn exchange(&mut self, mosi: u16, bits: u8) -> u16;
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum SpiDeviceModel {
    Loopback,
    /// Previous MOSI, initially zero and cleared on deselection.
    Echo {
        previous: u16,
    },
    /// Byte frames only. The first byte after selection sets the low seven
    /// address bits and chooses read (bit 7 set) or write (clear). Each subsequent
    /// byte reads or writes one register, incrementing modulo 256. Command and
    /// write responses are zero. Other frame sizes are ignored.
    RegisterFile {
        // Fixed dimensions keep the serialized array length invariant with serde.
        regs: Box<[[u8; 16]; 16]>,
        command: Option<(u8, bool)>,
    },
    /// Single-lane W25Q with private, initially erased storage.
    Nor {
        flash: Box<SpiNor>,
        storage: Vec<u8>,
    },
}

impl SpiDeviceModel {
    pub fn echo() -> Self {
        Self::Echo { previous: 0 }
    }

    pub fn register_file() -> Self {
        Self::RegisterFile {
            regs: Box::default(),
            command: None,
        }
    }

    pub fn nor() -> Self {
        let flash = Box::<SpiNor>::default();
        Self::Nor {
            storage: vec![255; flash.capacity],
            flash,
        }
    }
}

fn mask(bits: u8) -> u16 {
    u16::MAX >> (16 - bits)
}

impl SpiDevice for SpiDeviceModel {
    fn select(&mut self, selected: bool) {
        match self {
            Self::Echo { previous } if !selected => *previous = 0,
            Self::RegisterFile { command, .. } => *command = None,
            Self::Nor { flash, storage } => flash.set_selected(selected, storage),
            _ => {}
        }
    }

    fn exchange(&mut self, mosi: u16, bits: u8) -> u16 {
        let mosi = mosi & mask(bits);
        let result = match self {
            Self::Loopback => mosi,
            Self::Echo { previous } => std::mem::replace(previous, mosi),
            Self::RegisterFile { command, regs } => {
                if bits != 8 {
                    return 0;
                }
                if let Some((addr, read)) = command {
                    let reg = &mut regs.as_flattened_mut()[*addr as usize];
                    *addr = addr.wrapping_add(1);
                    if *read {
                        *reg as u16
                    } else {
                        *reg = mosi as u8;
                        0
                    }
                } else {
                    *command = Some((mosi as u8 & 127, mosi & 128 != 0));
                    0
                }
            }
            Self::Nor { flash, storage } => {
                flash.shift(mosi.into(), bits, 1, LineLevels::default(), storage) as u16
            }
        };
        result & mask(bits)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Attachment {
    pub model: SpiDeviceModel,
    pub cs: Option<u16>,
    pub selected: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SpiPort {
    devices: Vec<Attachment>,
    pub idle_miso: u16,
    /// Number of frames with multiple drivers. Contention resolves by wired AND.
    pub conflicts: u64,
}

impl Default for SpiPort {
    fn default() -> Self {
        Self {
            devices: Vec::new(),
            idle_miso: u16::MAX,
            conflicts: 0,
        }
    }
}

impl SpiPort {
    /// An absent CS means permanently selected. Pin keys are local to the SoC.
    pub fn attach(&mut self, mut model: SpiDeviceModel, cs: Option<u16>) -> usize {
        let selected = cs.is_none();
        model.select(selected);
        let i = self.devices.len();
        self.devices.push(Attachment {
            model,
            cs,
            selected,
        });
        i
    }

    pub fn devices(&self) -> &[Attachment] {
        &self.devices
    }

    pub fn device_mut(&mut self, i: usize) -> Option<&mut SpiDeviceModel> {
        self.devices.get_mut(i).map(|a| &mut a.model)
    }

    pub fn is_empty(&self) -> bool {
        self.devices.is_empty()
    }

    pub fn set_cs_level(&mut self, pin_key: u16, high: bool) {
        for d in &mut self.devices {
            if d.cs == Some(pin_key) && d.selected == high {
                d.selected = !high;
                d.model.select(!high);
            }
        }
    }

    pub fn exchange(&mut self, mosi: u16, bits: u8) -> u16 {
        let mut drivers = 0;
        let mut result = mask(bits);
        for d in &mut self.devices {
            if d.selected {
                drivers += 1;
                result &= d.model.exchange(mosi, bits);
            }
        }
        if drivers > 1 {
            self.conflicts = self.conflicts.saturating_add(1)
        }
        if drivers == 0 {
            result & self.idle_miso
        } else {
            result
        }
    }
}

impl RestoreState for SpiDeviceModel {
    fn validate_restored(&self) -> Result<(), StateError> {
        match self {
            Self::Nor { flash, storage } => {
                flash.validate_restored()?;
                if storage.len() != flash.capacity {
                    return Err(StateError::InvalidState("SPI NOR storage".into()));
                }
            }
            Self::RegisterFile {
                regs,
                command: Some((addr, _)),
            } if usize::from(*addr) >= regs.as_flattened().len() => {
                return Err(StateError::InvalidState("SPI register address".into()));
            }
            _ => {}
        }
        Ok(())
    }
    fn rebuild_caches(&mut self) {}
}

impl RestoreState for SpiPort {
    fn validate_restored(&self) -> Result<(), StateError> {
        for d in &self.devices {
            d.model.validate_restored()?;
            if (d.cs.is_none() && !d.selected)
                || match &d.model {
                    SpiDeviceModel::Nor { flash, .. } => flash.selected() != d.selected,
                    SpiDeviceModel::RegisterFile { command, .. } => {
                        !d.selected && command.is_some()
                    }
                    SpiDeviceModel::Echo { previous } => !d.selected && *previous != 0,
                    SpiDeviceModel::Loopback => false,
                }
            {
                return Err(StateError::InvalidState("SPI selection".into()));
            }
        }
        Ok(())
    }
    fn rebuild_caches(&mut self) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selection_and_contention() {
        let mut port = SpiPort::default();
        assert!(port.is_empty());
        assert_eq!(port.exchange(0, 5), 31);
        let i = port.attach(SpiDeviceModel::echo(), Some(1));
        assert!(port.device_mut(i).is_some());
        assert_eq!(port.exchange(0, 16), 65535);
        port.set_cs_level(1, false);
        assert_eq!(port.exchange(0x1a, 4), 0);
        port.set_cs_level(1, false);
        assert_eq!(port.exchange(12, 8), 10);
        port.attach(SpiDeviceModel::Loopback, None);
        assert_eq!(port.exchange(10, 8), 8);
        assert_eq!(port.conflicts, 1);
        port.set_cs_level(1, true);
        assert_eq!(port.exchange(0x1234, 16), 0x1234);
        port.set_cs_level(1, false);
        assert_eq!(port.exchange(255, 8), 0);
        assert_eq!(port.devices().len(), 2);
    }

    #[test]
    fn registers() {
        // Non-byte frames must leave the command boundary intact.
        let mut d = SpiDeviceModel::register_file();
        d.select(true);
        assert_eq!(d.exchange(1, 4), 0);
        for byte in [127, 42, 43] {
            assert_eq!(d.exchange(byte, 8), 0);
        }
        d.select(false);
        d.select(true);
        assert_eq!(d.exchange(255, 8), 0);
        assert_eq!(d.exchange(0, 8), 42);
        assert_eq!(d.exchange(0, 8), 43);
    }

    #[test]
    fn jedec() {
        let mut p = SpiPort::default();
        p.attach(SpiDeviceModel::nor(), None);
        p.exchange(0x9f, 8);
        assert_eq!(p.exchange(0, 16), 0xef40);
    }
}

#[cfg(test)]
mod restore_tests {
    use super::*;
    use essiun_core::state::RestoreState;

    #[test]
    fn selection_and_storage_must_match() {
        let mut p = SpiPort::default();
        p.attach(SpiDeviceModel::Loopback, None);
        p.devices[0].selected = false;
        assert!(p.validate_restored().is_err());
        p.devices[0].selected = true;
        p.attach(SpiDeviceModel::nor(), Some(2));
        p.validate_restored().unwrap();
        p.devices[1].selected = true;
        assert!(p.validate_restored().is_err());
        p.devices[1].selected = false;
        let SpiDeviceModel::Nor { storage, .. } = &mut p.devices[1].model else {
            unreachable!()
        };
        storage.pop();
        assert!(p.validate_restored().is_err());
    }

    #[test]
    fn deselection_clears_frame_state() {
        for model in [SpiDeviceModel::echo(), SpiDeviceModel::register_file()] {
            let mut p = SpiPort::default();
            p.attach(model, Some(0));
            p.set_cs_level(0, false);
            p.exchange(42, 8);
            p.validate_restored().unwrap();
            p.devices[0].selected = false;
            assert!(p.validate_restored().is_err());
            p.devices[0].selected = true;
            p.set_cs_level(0, true);
            p.validate_restored().unwrap();
        }
    }

    #[test]
    fn register_cursor_wraps_after_restore() {
        let mut d = SpiDeviceModel::register_file();
        d.exchange(127, 8);
        for _ in 127..255 {
            d.exchange(0, 8);
        }
        d.validate_restored().unwrap();
        d.exchange(42, 8);
        assert!(matches!(
            d,
            SpiDeviceModel::RegisterFile {
                command: Some((0, false)),
                ..
            }
        ));
    }
}
