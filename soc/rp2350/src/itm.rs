//! RP2350 tables 128–131. Capture software source packets before formatting.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct Itm {
    pub trace: bool,
    ports: u32,
    control: u32,
    /// ITM_TPR: the groups of eight ports that need privilege.
    privileged_ports: u32,
    #[serde(skip)]
    pub packets: Vec<u8>,
}

impl Itm {
    pub fn read(&self, offset: u32) -> u32 {
        match offset {
            0..=0x7c => u32::from(self.trace && self.control & 1 != 0),
            0xe00 => self.ports,
            0xe40 => self.privileged_ports,
            0xe80 => self.control,
            _ => 0,
        }
    }

    pub fn write(&mut self, offset: u32, value: u32, width: u32, privileged: bool) -> bool {
        // Armv8-M ARM D1.2.158 to D1.2.161: unprivileged writes are ignored,
        // except to the ports that ITM_TPR opens.
        let open = offset <= 0x7c && self.privileged_ports & 1 << (offset / 32) == 0;
        if !privileged && !open {
            return true;
        }
        match offset {
            0..=0x7c => {
                let port = offset / 4;
                if !self.trace || self.control & 1 == 0 || self.ports & (1 << port) == 0 {
                    return true;
                }
                // Bound host recording independently of the chip's FIFO.
                if self.packets.len() + 1 + width as usize > 65536 {
                    return false;
                }
                let size = if width == 4 { 3 } else { width };
                self.packets.push((port << 3 | size) as u8);
                self.packets
                    .extend_from_slice(&value.to_le_bytes()[..width as usize]);
            }
            0xe00 => self.ports = value,
            0xe40 => self.privileged_ports = value & 0xf,
            0xe80 => {
                self.control = value & 0x7f0001;
                return value & 0xf3e == 0;
            }
            _ => return false,
        }
        true
    }
}
