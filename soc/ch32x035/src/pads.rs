//! GPIO observations at the package boundary.
use crate::System;

/// GPIO bank in bus order.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortId {
    /// GPIOA
    A,
    /// GPIOB
    B,
    /// GPIOC
    C,
}

/// External connection to one pin.
#[derive(serde::Serialize, serde::Deserialize, Default, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Drive {
    /// No external connection.
    #[default]
    Floating,
    /// Weak high.
    PullUp,
    /// Weak low.
    PullDown,
    /// Driven high.
    High,
    /// Driven low.
    Low,
}

/// Resolved input and local output driver.
#[derive(serde::Serialize, serde::Deserialize, Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pad {
    /// Sampled level, low for an undriven net.
    pub high: bool,
    /// Whether this output actively drives the net.
    pub output_enabled: bool,
}

/// A change in either pad signal.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub struct PadEdge {
    /// Routed transmitter bit period at this edge.
    pub uart_bit_ticks: Option<u64>,
    /// Time in 48 MHz ticks.
    pub tick: u64,
    /// GPIO bank.
    pub port: PortId,
    /// Zero-based pin index.
    pub pin: usize,
    /// Signals after the change.
    pub state: Pad,
}

impl System {
    /// Sample a pin, including the effects of external drivers.
    pub fn pad(&self, port: PortId, pin: usize) -> Option<Pad> {
        self.bus.pads[port as usize].get(pin).copied()
    }

    /// Change an external connection at the current virtual time.
    pub fn drive_pad(&mut self, port: PortId, pin: usize, drive: Drive) -> Result<(), String> {
        *self.bus.external[port as usize]
            .get_mut(pin)
            .ok_or("invalid GPIO pin")? = drive;
        self.bus.now = self.now;
        self.bus.sync();
        self.bus.resolve()?;
        self.bus.external_change(&mut self.hart.pfic);
        Ok(())
    }

    /// Changes since the last drain, ordered by time and then pin.
    pub fn pad_edges(&self) -> &[PadEdge] {
        &self.bus.edges
    }

    /// Drain the observation buffer.
    pub fn take_pad_edges(&mut self) -> Vec<PadEdge> {
        std::mem::take(&mut self.bus.edges)
    }
}
