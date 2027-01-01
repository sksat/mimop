//! APS6404-like device on the dedicated second QMI select.
use super::Qmi;
const SIZE: usize = 8 << 20;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(super) struct Psram {
    pub(super) bytes: Vec<u8>,
    qpi: bool,
    command: Option<u8>,
    index: usize,
    address: usize,
    warned: bool,
}
impl Psram {
    pub(super) fn deselect(&mut self) {
        self.command = None;
        self.index = 0;
        self.address = 0;
    }
    fn warn(&mut self) {
        if !std::mem::replace(&mut self.warned, true) {
            eprintln!("unsupported APS6404 command or lane format on QMI CS1");
        }
    }
    pub(super) fn shift(&mut self, b: u8, lanes: u8) -> u8 {
        let Some(cmd) = self.command else {
            if lanes != if self.qpi { 4 } else { 1 } {
                self.warn();
                self.command = Some(0);
                return 0xff;
            }
            self.command = Some(b);
            match b {
                0x35 => self.qpi = true,
                0xf5 | 0x99 => self.qpi = false,
                0x66 | 0x9f | 2 | 0x38 | 0x03 | 0x0b | 0xeb => {}
                _ => self.warn(),
            }
            return 0xff;
        };
        self.index = self.index.saturating_add(1);
        if self.index <= 3 {
            self.address = (self.address << 8 | b as usize) & (SIZE - 1);
            return 0xff;
        }
        if cmd == 0x9f {
            return match self.index {
                4 => 0xd,
                5 => 0x5d,
                6 => 0x40,
                _ => 0xff,
            };
        }
        if (cmd == 0xeb && self.index <= 6) || (cmd == 0x0b && self.index == 4) {
            return 0xff;
        }
        let out = match cmd {
            2 | 0x38 => {
                self.bytes[self.address] = b;
                0xff
            }
            3 | 0xb | 0xeb => self.bytes[self.address],
            _ => 0xff,
        };
        self.address = (self.address + 1) & (SIZE - 1);
        out
    }
}
impl Qmi {
    pub(crate) fn inherit_psram(&mut self, other: &mut Self) {
        self.psram = other.psram.take();
    }
    pub fn attach_psram(&mut self) -> Result<(), String> {
        if self.psram.is_some() {
            return Err("QMI CS1 already occupied".into());
        }
        self.psram = Some(Psram {
            bytes: vec![0; SIZE],
            qpi: false,
            command: None,
            index: 0,
            address: 0,
            warned: false,
        });
        Ok(())
    }
    pub(crate) fn psram_mapped(&self, a: u32) -> bool {
        matches!(a >> 24, 0x11 | 0x15 | 0x1d)
            && self.psram.is_some()
            && !self.xip_blocked()
            && self.allowed(a)
            && self.physical(a).is_some()
    }
    pub(super) fn physical(&self, a: u32) -> Option<usize> {
        let offset = if a >> 24 == 0x1d {
            a
        } else {
            self.translate_address(a)?
        };
        Some(offset as usize & (SIZE - 1))
    }
    fn format(&mut self, write: bool) -> bool {
        let i = if write { 0x2c / 4 } else { 0x24 / 4 };
        let fmt = self.registers[i];
        let cmd = self.registers[i + 1] as u8;
        let Some(ram) = &mut self.psram else {
            return false;
        };
        let ok = if ram.qpi {
            cmd == if write { 0x38 } else { 0xeb } && fmt & 0x1000_d30f == 0x120a
        } else {
            matches!((write, cmd), (true, 2) | (false, 3 | 0xb)) && fmt & 0x1000_d30f == 0x1000
        };
        if !ok {
            ram.warn()
        }
        ok
    }
    pub(super) fn psram_read<const N: usize>(&mut self, a: u32) -> Option<[u8; N]> {
        let i = self.physical(a)?;
        if !self.format(false) {
            return Some([0xff; N]);
        }
        self.psram.as_ref()?.bytes.get(i..i + N)?.try_into().ok()
    }
    pub(super) fn writeback(&mut self, old: Option<mimop_rp_common::xip::Writeback>) {
        if let Some((a, line)) = old
            && let Some(i) = self.physical(a)
            && self.format(true)
            && let Some(ram) = &mut self.psram
        {
            ram.bytes[i..i + 8].copy_from_slice(&line);
            self.charge(a, 8, true);
        }
    }
    pub(super) fn psram_write(
        &mut self,
        a: u32,
        data: &[u8],
        bus: Option<&mut super::SimpleBus>,
    ) -> bool {
        if !self.psram_mapped(a) {
            return false;
        }
        if self.xip_ctrl & 0x800 == 0 {
            return true;
        }
        let offset = a & 0x3ffffff;
        if a >> 24 == 0x11 && self.cache_enabled() {
            self.charge(a & !7, 8, false);
            let Some(mut line) = self.psram_read::<8>(a & !7) else {
                return false;
            };
            let start = (a & 7) as usize;
            let Some(dst) = line.get_mut(start..start + data.len()) else {
                return false;
            };
            dst.copy_from_slice(data);
            let victim = self.cache.fill(offset, line, self.way(), self.cache.exact);
            if self.flash_override {
                self.flash_override = self.cache.has_flash_override();
            }
            if let Some(bus) = bus {
                self.propagate(bus, victim);
            } else if victim.is_some_and(|(a, _)| a < 0x1000000) {
                eprintln!("QMI flash writeback requires mapped bus access");
            } else {
                self.writeback(victim);
            }
            if self.cache.store(offset, line, self.way()) {
                return true;
            }
        }
        let Some(i) = self.physical(a) else {
            return false;
        };
        self.charge(a, data.len(), true);
        if !self.format(true) {
            return false;
        }
        let Some(dst) = self
            .psram
            .as_mut()
            .unwrap()
            .bytes
            .get_mut(i..i + data.len())
        else {
            return false;
        };
        dst.copy_from_slice(data);
        true
    }
}
