//! RP2040 §2.6.3.4 and §2.6.3.6. Flash reads complete immediately
//! whenever the two-word FIFO has space.
use crate::bus::FlatMemory;
use std::collections::VecDeque;

const STAT: u32 = 0x1400_0008;
const STREAM_ADDR: u32 = 0x1400_0014;
const STREAM_CTR: u32 = 0x1400_0018;
const STREAM_FIFO: u32 = 0x1400_001c;
const XIP_AUX: u32 = 0x5040_0000;

#[derive(Debug, Default, Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct Stream {
    addr: u32,
    count: u32,
    fifo: VecDeque<u32>,
}
impl Stream {
    pub fn valid(&self) -> bool {
        self.fifo.len() <= 2 && self.addr & 3 == 0 && self.count < 1 << 22
    }
    pub fn dreq(&self) -> bool {
        !self.fifo.is_empty()
    }
    pub fn peek(&self, addr: u32) -> Option<u32> {
        Some(match addr {
            STAT => {
                1 | match self.fifo.len() {
                    0 => 2,
                    1 => 0,
                    _ => 4,
                }
            }
            STREAM_ADDR => self.addr,
            STREAM_CTR => self.count,
            STREAM_FIFO | XIP_AUX => self.fifo.front().copied().unwrap_or_default(),
            _ => return None,
        })
    }
    pub fn read(&mut self, addr: u32, flash: &FlatMemory) -> Option<u32> {
        if matches!(addr, STREAM_FIFO | XIP_AUX) {
            let value = self.fifo.pop_front().unwrap_or_default();
            self.fill(flash);
            Some(value)
        } else {
            self.peek(addr)
        }
    }
    pub fn write(&mut self, addr: u32, value: u32, flash: &FlatMemory) -> bool {
        match addr {
            STREAM_ADDR => self.addr = value & !3,
            STREAM_CTR => {
                self.count = value & 0x003f_ffff;
                self.fill(flash);
            }
            STAT | STREAM_FIFO => (),
            _ => return false,
        }
        true
    }
    fn fill(&mut self, flash: &FlatMemory) {
        while self.count != 0 && self.fifo.len() < 2 {
            let address = flash.base() + (self.addr % flash.size() as u32);
            self.fifo
                .push_back(flash.read32(address).unwrap_or_default());
            self.addr = self.addr.wrapping_add(4);
            self.count -= 1;
        }
    }
}
