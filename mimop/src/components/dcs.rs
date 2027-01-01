//! Four-wire MIPI DCS writes. Only pixels on the glass need storage:
//! the address counter traverses the full window, including hidden pixels.
use crate::{
    board_io::Framebuffer,
    state::{RestoreState, StateError},
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy)]
pub struct Profile {
    pub name: &'static str,
    pub component: &'static str,
    pub memory: [u16; 2],
    pub glass: [u16; 2],
    pub direct_at_origin: bool,
}

impl Profile {
    pub fn fits(self, width: u16, height: u16, offset: [u16; 2]) -> bool {
        let [w, h] = self.memory;
        (1..=w).contains(&width)
            && (1..=h).contains(&height)
            && offset[0] <= w - width
            && offset[1] <= h - height
    }
    fn address_space(self, width: u16, height: u16, offset: [u16; 2]) -> [u16; 2] {
        if self.direct_at_origin && offset == [0; 2] {
            [width, height]
        } else {
            self.memory
        }
    }
}

pub trait Controller {
    const PROFILE: Profile;
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Display<C> {
    #[serde(skip)]
    controller: std::marker::PhantomData<C>,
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

impl<C: Controller> Display<C> {
    pub fn new(pins: [u16; 3], width: u16, height: u16) -> Self {
        Self::with_offset(pins, width, height, [0; 2])
    }
    pub fn with_offset(pins: [u16; 3], width: u16, height: u16, offset: [u16; 2]) -> Self {
        let [w, h] = C::PROFILE.address_space(width, height, offset);
        Self {
            controller: std::marker::PhantomData,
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
            columns: [0, w - 1],
            rows: [0, h - 1],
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
        C::PROFILE.address_space(self.width, self.height, self.offset)
    }
    fn reject(&mut self, reason: std::fmt::Arguments<'_>) {
        self.unsupported = Some(format!("unsupported: {} {reason}", C::PROFILE.name));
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
                    _ => self.reject(format_args!("command {word:#x}")),
                }
            }
            (true, 8) => self.data(word as u8),
            (true, 16) => {
                for b in word.to_be_bytes() {
                    self.data(b);
                }
            }
            _ => self.reject(format_args!("{bits}-bit frame")),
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
                    self.reject(format_args!("COLMOD {a:#x}"));
                }
            }
            0x2a => self.columns = [u16::from_be_bytes([a, b]), u16::from_be_bytes([c, d])],
            0x2b => self.rows = [u16::from_be_bytes([a, b]), u16::from_be_bytes([c, d])],
            0x2c => {
                if !self.rgb565 {
                    self.reject(format_args!("RAMWR requires RGB565"));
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
impl<C: Controller> RestoreState for Display<C> {
    fn validate_restored(&self) -> Result<(), StateError> {
        if !C::PROFILE.fits(self.width, self.height, self.offset)
            || self.pins.iter().any(|&p| p >= 48)
            || self.rgb.len() != usize::from(self.width) * usize::from(self.height) * 3
            || self.count
                >= match self.cmd {
                    0x2a | 0x2b => 4,
                    0x2c => 2,
                    _ => 1,
                }
        {
            return Err(StateError::InvalidState(format!(
                "{} geometry or parser",
                C::PROFILE.name
            )));
        }
        Ok(())
    }
    fn rebuild_caches(&mut self) {}
}
