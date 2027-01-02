//! An SPI master outside the chip, which moves a message to and from the AVR slave.

use super::frame::{bit, samples, shown};
use mimop::board_io::{SpiResult, SpiTransfer};

/// The level of SS, SCK and MOSI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Lines {
    pub(super) ss: bool,
    pub(super) sck: bool,
    pub(super) mosi: bool,
}

/// It uses the clock mode and bit order that the AVR has selected when SS falls.
/// SS leads the first edge and trails the last one by half a period of SCK.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct Host {
    request: SpiTransfer,
    clock: u32,
    cpol: bool,
    cpha: bool,
    lsb_first: bool,
    edges: u32,
    left: u32,
    fraction: u32,
    input: u8,
    driven: bool,
    replies: Vec<Option<u16>>,
}

impl Host {
    pub(super) fn new(
        request: SpiTransfer,
        clock: u32,
        [cpol, cpha, lsb_first]: [bool; 3],
    ) -> Self {
        let mut host = Self {
            request,
            clock,
            cpol,
            cpha,
            lsb_first,
            edges: 0,
            left: 0,
            fraction: 0,
            input: 0,
            driven: true,
            replies: vec![],
        };
        host.wait();
        host
    }

    fn wait(&mut self) {
        let edges = 2 * u64::from(self.request.hz);
        let clocks = u64::from(self.clock) + u64::from(self.fraction);
        self.left = (clocks / edges) as u32;
        self.fraction = (clocks % edges) as u32;
    }

    pub(super) fn set_clock(&mut self, hz: u32) {
        if hz != self.clock {
            self.left =
                crate::system::clock::rescale(self.left.into(), self.clock, hz).max(1) as u32;
            self.fraction = 0;
            self.clock = hz;
        }
    }

    pub(super) fn next_edge_in(&self) -> u64 {
        self.left.into()
    }

    fn all_edges(&self) -> u32 {
        16 * self.request.words.len() as u32
    }

    pub(super) fn lines(&self) -> Lines {
        let position = shown(self.edges, self.cpha).min(self.all_edges() / 2 - 1);
        let word = self.ordered(self.request.words[position as usize / 8] as u8);
        Lines {
            ss: self.edges > self.all_edges(),
            sck: self.cpol != (self.edges % 2 == 1 && self.edges <= self.all_edges()),
            mosi: bit(word, position % 8),
        }
    }

    fn ordered(&self, byte: u8) -> u8 {
        if self.lsb_first {
            byte.reverse_bits()
        } else {
            byte
        }
    }

    /// Advance to the next edge at most. Returns whether it was reached. `miso` is the level
    /// before the edge, if the slave drives the pin.
    pub(super) fn advance(&mut self, clocks: u64, miso: Option<bool>) -> bool {
        self.left -= clocks as u32;
        if self.left != 0 {
            return false;
        }
        self.edges += 1;
        if self.edges <= self.all_edges() {
            if samples(self.edges, self.cpha) {
                self.input = self.input << 1 | u8::from(miso.unwrap_or(true));
                self.driven &= miso.is_some();
            }
            if self.edges.is_multiple_of(16) {
                let reply = self.driven.then(|| self.ordered(self.input).into());
                self.replies.push(reply);
                self.driven = true;
            }
            self.wait();
        }
        true
    }

    pub(super) fn finished(&self) -> bool {
        self.edges > self.all_edges()
    }

    pub(super) fn into_result(self) -> SpiResult {
        SpiResult {
            bus: self.request.bus,
            words: self.replies,
        }
    }

    pub(super) fn is_valid(&self) -> bool {
        self.request.validate().is_ok()
            && self.request.bus == 0
            && self.request.words.iter().all(|&word| word <= 0xff)
            && self.left != 0
            && self.edges <= self.all_edges()
            && self.replies.len() == self.edges as usize / 16
    }
}
