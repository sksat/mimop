//! Parallel memories own their image. Export bytes explicitly to persist changes.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
enum State {
    Sram,
    Nor(Nor),
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
enum Nor {
    Array,
    Unlock,
    Command,
    Program,
    Erase,
    EraseUnlock,
    EraseConfirm,
    Id,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExternalMemory {
    image: Vec<u8>,
    state: State,
}

impl ExternalMemory {
    pub fn sram(image: Vec<u8>) -> Self {
        Self {
            image,
            state: State::Sram,
        }
    }
    /// AMD command set with 64 KiB erase sectors.
    pub fn nor(image: Vec<u8>) -> Self {
        Self {
            image,
            state: State::Nor(Nor::Array),
        }
    }
    pub fn bytes(&self) -> &[u8] {
        &self.image
    }
    pub fn valid(&self) -> bool {
        self.image.len().is_power_of_two()
            && (4..=64 << 20).contains(&self.image.len())
            && (!self.is_nor() || self.image.len() >= 65536)
    }
    pub fn is_nor(&self) -> bool {
        matches!(self.state, State::Nor(_))
    }
    pub fn access(
        &mut self,
        offset: usize,
        n: usize,
        width: usize,
        write: Option<u32>,
    ) -> Result<u32, &'static str> {
        if !self.valid()
            || !matches!(width, 1 | 2 | 4)
            || !matches!(n, 1 | 2 | 4)
            || !offset.is_multiple_of(n)
        {
            return Err("invalid parallel memory access");
        }
        let mut bytes = write.unwrap_or_default().to_le_bytes();
        for (i, chunk) in bytes[..n].chunks_mut(width).enumerate() {
            let at = (offset + i * width) & (self.image.len() - 1);
            let range = at..at + chunk.len();
            if write.is_none() {
                if self.state == State::Nor(Nor::Id) {
                    chunk.fill(0);
                    chunk[0] = match at / width {
                        0 => 1,
                        1 => 0x7e,
                        _ => 0,
                    };
                } else {
                    chunk.copy_from_slice(&self.image[range]);
                }
            } else if let State::Nor(ref mut state) = self.state {
                use Nor::*;
                *state = match (*state, (at / width) & 0x7ff, chunk[0]) {
                    (Program, _, _) => {
                        for (cell, &v) in self.image[range].iter_mut().zip(chunk.iter()) {
                            *cell &= v;
                        }
                        Array
                    }
                    (_, _, 0xf0) => Array,
                    (Array, 0x555, 0xaa) => Unlock,
                    (Unlock, 0x2aa, 0x55) => Command,
                    (Command, 0x555, 0xa0) => Program,
                    (Command, 0x555, 0x90) => Id,
                    (Command, 0x555, 0x80) => Erase,
                    (Erase, 0x555, 0xaa) => EraseUnlock,
                    (EraseUnlock, 0x2aa, 0x55) => EraseConfirm,
                    (EraseConfirm, 0x555, 0x10) => {
                        self.image.fill(255);
                        Array
                    }
                    (EraseConfirm, _, 0x30) => {
                        let base = at & !65535;
                        self.image[base..base + 65536].fill(255);
                        Array
                    }
                    _ => return Err("unsupported parallel NOR command"),
                };
            } else {
                self.image[range].copy_from_slice(chunk);
            }
        }
        Ok(u32::from_le_bytes(bytes))
    }
}

/// Large-page NAND. Each 2 KiB page has 64 spare bytes, 64 pages per erase block.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Nand {
    image: Vec<u8>,
    spare: Vec<u8>,
    command: u8,
    address: Vec<u8>,
    cursor: usize,
    buffer: Vec<u8>,
}
impl Nand {
    pub fn new(image: Vec<u8>) -> Result<Self, &'static str> {
        if !image.len().is_power_of_two() || !(131072..=1 << 28).contains(&image.len()) {
            return Err("invalid NAND size");
        }
        Ok(Self {
            spare: vec![255; image.len() / 32],
            image,
            command: 255,
            address: Vec::new(),
            cursor: 0,
            buffer: Vec::new(),
        })
    }
    pub fn valid(&self) -> bool {
        self.image.len().is_power_of_two()
            && (131072..=1 << 28).contains(&self.image.len())
            && self.spare.len() == self.image.len() / 32
            && self.cursor <= 2112
            && self.address.len() <= 5
            && self.buffer.len() <= 2112
    }
    pub fn bytes(&self) -> &[u8] {
        &self.image
    }
    fn row(&self) -> Result<usize, &'static str> {
        let address = if self.command == 0x60 {
            &self.address[..]
        } else {
            self.address.get(2..).ok_or("missing NAND column")?
        };
        if !(2..=3).contains(&address.len()) {
            return Err("missing NAND row");
        }
        let row = address
            .iter()
            .rev()
            .fold(0usize, |n, &b| n * 256 + b as usize);
        if row >= self.image.len() / 2048 {
            return Err("invalid NAND row");
        }
        Ok(row)
    }
    fn column(&self) -> Result<usize, &'static str> {
        let col = self
            .address
            .first_chunk::<2>()
            .ok_or("missing NAND column")?;
        Ok(u16::from_le_bytes(*col) as usize)
    }
    fn command(&mut self, c: u8) -> Result<(), &'static str> {
        match (self.command, c) {
            (_, 0 | 0x60 | 0x80 | 0x90 | 0xff | 0x70) => {
                self.cursor = 0;
                self.address.clear();
                self.buffer.clear();
            }
            (0, 0x30) => {
                self.row()?;
                let at = self.column()?;
                if at >= 2112 {
                    return Err("invalid NAND column");
                }
                self.cursor = at;
            }
            (0x80, 0x10) => {
                let row = self.row()?;
                let at = self.column()?;
                if at + self.buffer.len() > 2112 {
                    return Err("NAND page overflow");
                }
                for (i, &v) in self.buffer.iter().enumerate() {
                    let pos = at + i;
                    if pos < 2048 {
                        self.image[row * 2048 + pos] &= v;
                    } else {
                        self.spare[row * 64 + pos - 2048] &= v;
                    }
                }
                self.buffer.clear();
            }
            (0x60, 0xd0) => {
                let start = self.row()? & !63;
                self.image[start * 2048..(start + 64) * 2048].fill(255);
                self.spare[start * 64..(start + 64) * 64].fill(255);
            }
            _ => return Err("unsupported NAND command"),
        }
        self.command = c;
        Ok(())
    }
    pub fn cycle(&mut self, section: u32, value: Option<u8>) -> Result<u8, &'static str> {
        match (section, value, self.command) {
            (1, Some(c), _) => self.command(c)?,
            (2 | 3, Some(a), 0 | 0x60 | 0x80 | 0x90) if self.address.len() < 5 => {
                self.address.push(a)
            }
            (0, Some(v), 0x80) if self.buffer.len() < 2112 => self.buffer.push(v),
            (0, None, 0x70) => return Ok(0xc0),
            (0, None, 0x30) if self.cursor < 2112 => {
                let row = self.row()?;
                let pos = self.cursor;
                self.cursor += 1;
                return Ok(if pos < 2048 {
                    self.image[row * 2048 + pos]
                } else {
                    self.spare[row * 64 + pos - 2048]
                });
            }
            (0, None, 0x90) if self.address == [0] && self.cursor < 5 => {
                let id = [0x2c, 0xda, 0x90, 0x95, 0x46][self.cursor];
                self.cursor += 1;
                return Ok(id);
            }
            _ => return Err("unsupported NAND cycle"),
        }
        Ok(0)
    }
}
