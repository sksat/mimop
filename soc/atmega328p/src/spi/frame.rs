//! One byte on the wires of an SPI master.

use mimop::components::spi_target::SpiPort;

const EDGES: u32 = 16;

/// The bytes are in wire order, the first bit at the top.
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub(crate) struct Frame {
    left: u32,
    half_period: u32,
    output: u8,
    /// The answer of the selected components. Without one, the input pin decides.
    reply: Option<u8>,
    input: u8,
    cpha: bool,
}

impl Frame {
    pub(crate) fn new(output: u8, reply: Option<u8>, half_period: u32, cpha: bool) -> Self {
        Self {
            left: EDGES * half_period,
            half_period,
            output,
            reply,
            input: 0,
            cpha,
        }
    }

    /// Exchange a byte with the selected components and put it on the wires.
    pub(crate) fn exchange(port: &mut SpiPort, output: u8, half_period: u32, cpha: bool) -> Self {
        let mut driven = false;
        let reply = port.exchange_routed(output.into(), 8, |_, value| value, |_| driven = true);
        // Components without a route have no pin to report.
        driven |= !port.has_routes() && !port.is_empty();
        Self::new(output, driven.then_some(reply as u8), half_period, cpha)
    }

    pub(crate) fn left(&self) -> u64 {
        self.left.into()
    }

    pub(crate) fn next_edge_in(&self) -> u64 {
        u64::from((self.left - 1) % self.half_period + 1)
    }

    fn edges(&self) -> u32 {
        EDGES - self.left.div_ceil(self.half_period)
    }

    /// Advance by at most [`left`](Self::left) clocks. Returns the received byte at the end.
    pub(crate) fn advance(&mut self, clocks: u64, pin: bool) -> Option<u8> {
        let before = self.edges();
        self.left -= clocks as u32;
        for edge in before + 1..=self.edges() {
            if samples(edge, self.cpha) {
                let level = self.reply.map_or(pin, |reply| bit(reply, (edge - 1) / 2));
                self.input = self.input << 1 | u8::from(level);
            }
        }
        (self.left == 0).then_some(self.input)
    }

    /// Whether SCK has left its idle level.
    pub(crate) fn clock(&self) -> bool {
        self.edges() % 2 == 1
    }

    pub(crate) fn output(&self) -> bool {
        bit(self.output, self.position())
    }

    /// The level that a component puts on the input pin.
    pub(crate) fn reply(&self) -> Option<bool> {
        self.reply.map(|reply| bit(reply, self.position()))
    }

    fn position(&self) -> u32 {
        shown(self.edges(), self.cpha).min(7)
    }

    pub(crate) fn is_valid(&self) -> bool {
        self.half_period != 0 && (1..=u64::from(self.half_period) * 16).contains(&self.left())
    }

    #[cfg(test)]
    pub(crate) fn answer(&mut self, byte: u8) {
        self.reply = Some(byte);
    }
}

/// Whether both ends sample on this edge. Edges count from 1, and odd ones lead.
pub(super) fn samples(edge: u32, cpha: bool) -> bool {
    (edge % 2 == 1) != cpha
}

/// The bit that a sender shows after this number of edges.
pub(super) fn shown(edges: u32, cpha: bool) -> u32 {
    edges.saturating_sub(cpha.into()) / 2
}

pub(super) fn bit(byte: u8, position: u32) -> bool {
    byte << position & 0x80 != 0
}
