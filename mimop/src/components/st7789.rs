//! ST7789V, four-wire serial writes (§8.4.5). GRAM contains logical RGB,
//! independent of the panel's inversion setting and backlight.
use crate::{
    board_io::Framebuffer,
    state::{RestoreState, StateError},
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Display {
    pub pins: [u16; 3],
    pub width: u16,
    pub height: u16,
    pub offset: [u16; 2],
    rgb: Vec<u8>,
    changes: u64,
    dc: bool,
    reset: bool,
    light: bool,
    awake: bool,
    on: bool,
    invert: bool,
    rgb565: bool,
    madctl: u8,
    columns: [u16; 2],
    rows: [u16; 2],
    x: u16,
    y: u16,
    cmd: u8,
    params: [u8; 4],
    count: u8,
    pub unsupported: Option<String>,
}

pub(crate) fn fits(width: u16, height: u16, offset: [u16; 2]) -> bool {
    (1..=240).contains(&width)
        && (1..=320).contains(&height)
        && offset[0] <= 240 - width
        && offset[1] <= 320 - height
}
impl Display {
    pub fn new(pins: [u16; 3], width: u16, height: u16) -> Self {
        Self::with_offset(pins, width, height, [0; 2])
    }
    pub fn with_offset(pins: [u16; 3], width: u16, height: u16, offset: [u16; 2]) -> Self {
        Self {
            pins,
            width,
            height,
            offset,
            rgb: vec![0; usize::from(width) * usize::from(height) * 3],
            changes: 0,
            dc: false,
            reset: false,
            light: false,
            awake: false,
            on: false,
            invert: false,
            rgb565: false,
            madctl: 0,
            columns: [0, if offset == [0; 2] { width - 1 } else { 239 }],
            rows: [0, if offset == [0; 2] { height - 1 } else { 319 }],
            x: 0,
            y: 0,
            cmd: 0,
            params: [0; 4],
            count: 0,
            unsupported: None,
        }
    }
    pub fn frame(&self) -> Framebuffer<'_> {
        Framebuffer {
            width: self.width,
            height: self.height,
            rgb888: &self.rgb,
            frame_counter: self.changes,
            display_on: self.awake && self.on && !self.reset,
            backlight: self.light,
        }
    }
    // §7.4.5: active-low reset. Apply immediately, without analog recovery delays.
    pub fn pads(&mut self, levels: u64) {
        let [dc, rst, bl] = self.pins.map(|p| levels & (1 << p) != 0);
        if !rst && !self.reset {
            self.reset_controls();
        }
        self.reset = !rst;
        self.light = bl;
        self.dc = dc;
    }
    fn reset_controls(&mut self) {
        self.cmd = 0;
        self.count = 0;
        self.awake = false;
        self.on = false;
        self.invert = false;
        self.rgb565 = false;
        self.madctl = 0;
        let [w, h] = self.memory_size();
        self.columns = [0, w - 1];
        self.rows = [0, h - 1];
    }
    fn memory_size(&self) -> [u16; 2] {
        if self.offset == [0; 2] {
            [self.width, self.height]
        } else {
            [240, 320]
        }
    }
    pub fn write(&mut self, word: u16, bits: u8) {
        if self.reset || self.unsupported.is_some() {
            return;
        }
        match (self.dc, bits) {
            (false, 8) => {
                self.cmd = word as u8;
                self.count = 0;
                match self.cmd {
                    0 | 0x13 | 0x2a | 0x2b | 0x36 | 0x3a => {}
                    1 => self.reset_controls(),
                    0x10 | 0x11 => self.awake = self.cmd == 0x11,
                    0x20 | 0x21 => self.invert = self.cmd == 0x21,
                    0x28 | 0x29 => self.on = self.cmd == 0x29,
                    0x2c => {
                        self.x = self.columns[0];
                        self.y = self.rows[0];
                    }
                    _ => self.unsupported = Some(format!("unsupported: ST7789 command {word:#x}")),
                }
            }
            (true, 8) => self.data(word as u8),
            (true, 16) => {
                for b in word.to_be_bytes() {
                    self.data(b);
                }
            }
            _ => self.unsupported = Some(format!("unsupported: ST7789 {bits}-bit frame")),
        }
    }
    fn data(&mut self, b: u8) {
        // §§9.1.20–22: inclusive address windows, big-endian pairs.
        let need = match self.cmd {
            0x36 | 0x3a => 1,
            0x2a | 0x2b => 4,
            0x2c => 2,
            _ => return,
        };
        self.params[usize::from(self.count)] = b;
        self.count += 1;
        if self.count < need {
            return;
        }
        self.count = 0;
        let [a, b, c, d] = self.params;
        match self.cmd {
            0x36 => self.madctl = a,
            0x3a => {
                self.rgb565 = a & 7 == 5;
                if !self.rgb565 {
                    self.unsupported = Some(format!("unsupported: ST7789 COLMOD {a:#x}"));
                }
            }
            0x2a => self.columns = [u16::from_be_bytes([a, b]), u16::from_be_bytes([c, d])],
            0x2b => self.rows = [u16::from_be_bytes([a, b]), u16::from_be_bytes([c, d])],
            0x2c => {
                if !self.rgb565 {
                    self.unsupported = Some("unsupported: ST7789 RAMWR requires RGB565".into());
                    return;
                }
                self.pixel(u16::from_be_bytes([a, b]));
                return;
            }
            _ => unreachable!(),
        }
        self.cmd = 0;
    }
    fn pixel(&mut self, v: u16) {
        if self.columns[0] > self.columns[1] || self.rows[0] > self.rows[1] {
            return;
        }
        // §9.1.28: MV interchanges axes before physical MX/MY reflection.
        let (mut x, mut y) = (self.x, self.y);
        if self.x < self.columns[1] {
            self.x += 1
        } else {
            self.x = self.columns[0];
            self.y = if self.y < self.rows[1] {
                self.y + 1
            } else {
                self.rows[0]
            };
        }
        if self.madctl & 32 != 0 {
            std::mem::swap(&mut x, &mut y)
        }
        let [w, h] = self.memory_size();
        if self.madctl & 64 != 0 {
            x = (w - 1).wrapping_sub(x);
        }
        if self.madctl & 128 != 0 {
            y = (h - 1).wrapping_sub(y);
        }
        x = x.wrapping_sub(self.offset[0]);
        y = y.wrapping_sub(self.offset[1]);
        if x >= self.width || y >= self.height {
            return;
        }
        let expand = |c: u16| ((c << 3) | (c >> 2)) as u8;
        let g = (v >> 5) & 63;
        let mut rgb = [expand(v >> 11), ((g << 2) | (g >> 4)) as u8, expand(v & 31)];
        if self.madctl & 8 != 0 {
            rgb.swap(0, 2)
        }
        let i = 3 * (usize::from(y) * usize::from(self.width) + usize::from(x));
        if self.rgb[i..i + 3] != rgb {
            self.rgb[i..i + 3].copy_from_slice(&rgb);
            self.changes = self.changes.wrapping_add(1);
        }
    }
}
impl RestoreState for Display {
    fn validate_restored(&self) -> Result<(), StateError> {
        if !fits(self.width, self.height, self.offset)
            || self.pins.iter().any(|&p| p >= 48)
            || self.rgb.len() != usize::from(self.width) * usize::from(self.height) * 3
            || self.count
                >= match self.cmd {
                    0x2a | 0x2b => 4,
                    0x2c => 2,
                    _ => 1,
                }
        {
            return Err(StateError::InvalidState("ST7789 geometry or parser".into()));
        }
        Ok(())
    }
    fn rebuild_caches(&mut self) {}
}
#[cfg(test)]
mod tests {
    use super::*;
    // ST7789V §§9.1.20–22, 9.1.28: advance through hidden pixels before cropping.
    #[test]
    fn offset_window_after_axis_exchange() {
        let mut d = Display::with_offset([1, 2, 3], 1, 1, [0, 1]);
        d.pads(12);
        for (cmd, data) in [(0x3a, 0x55), (0x36, 0x20)] {
            d.write(cmd, 8);
            d.pads(14);
            d.write(data, 8);
            d.pads(12);
        }
        d.write(0x2a, 8);
        d.pads(14);
        d.write(0, 16);
        let mut d: Display = postcard::from_bytes(&postcard::to_allocvec(&d).unwrap()).unwrap();
        d.validate_restored().unwrap();
        d.write(1, 16);
        d.pads(12);
        d.write(0x2c, 8);
        d.pads(14);
        d.write(0xf800, 16);
        assert_eq!(d.rgb, [0, 0, 0]);
        d.write(0x07e0, 16);
        assert_eq!(d.rgb, [0, 255, 0]);
    }
    #[test]
    fn partial_pixel_survives_restore_and_only_changes_count() {
        let mut d = Display::new([1, 2, 3], 2, 2);
        d.pads(12);
        for c in [0x11, 0x29, 0x3a] {
            d.write(c, 8);
        }
        d.pads(14);
        d.write(0x55, 8);
        d.pads(12);
        d.write(0x2c, 8);
        d.pads(14);
        d.write(0xf8, 8);
        let bytes = postcard::to_allocvec(&d).unwrap();
        let mut d: Display = postcard::from_bytes(&bytes).unwrap();
        d.validate_restored().unwrap();
        d.write(0, 8);
        d.write(0x07e0, 16);
        d.write(0x001f, 16);
        d.write(0, 16);
        d.write(0xf800, 16);
        let f = d.frame();
        assert_eq!(f.rgb888, &[255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0]);
        assert_eq!(f.frame_counter, 3);
        assert!(f.display_on && f.backlight);
        d.pads(8);
        assert!(!d.frame().display_on);
        d.pads(12);
        d.write(0x11, 8);
        d.write(0x29, 8);
        assert!(d.frame().display_on);
        d.write(0x28, 8);
        assert!(!d.frame().display_on);
    }
    #[test]
    fn window_rotation_and_bgr() {
        let mut d = Display::new([1, 2, 3], 2, 2);
        for (cmd, data) in [
            (0x3a, &[0x55][..]),
            (0x36, &[0x68]),
            (0x2a, &[0, 1, 0, 1]),
            (0x2b, &[0, 0, 0, 0]),
            (0x2c, &[]),
        ] {
            d.pads(12);
            d.write(cmd, 8);
            d.pads(14);
            for &b in data {
                d.write(b, 8);
            }
        }
        d.write(0xf800, 16);
        assert_eq!(&d.frame().rgb888[9..], &[0, 0, 255]);
        assert_eq!(d.frame().frame_counter, 1);
    }
    // §8.6: releasing CSX after a whole byte pauses the command. Drivers that send the
    // command and its data as separate transactions depend on it.
    #[test]
    fn a_command_continues_after_chip_select_is_released() {
        use crate::components::spi_target::SpiComponent;
        let mut component = SpiComponent::St7789(Box::new(Display::new([1, 2, 3], 2, 2)));
        let mut transaction = |dc: bool, bytes: &[u8]| {
            if let SpiComponent::St7789(d) = &mut component {
                d.pads(if dc { 14 } else { 12 });
            }
            component.select(true);
            for &b in bytes {
                component.exchange(b.into(), 8);
            }
            component.select(false);
        };
        transaction(false, &[0x3a]);
        transaction(true, &[0x55]);
        transaction(false, &[0x2c]);
        transaction(true, &[0xf8]);
        transaction(true, &[0x00]);
        let SpiComponent::St7789(d) = &component else {
            unreachable!()
        };
        assert_eq!(&d.frame().rgb888[..3], &[255, 0, 0]);
    }
}
