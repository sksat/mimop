//! Host Ethernet frames and Clause 22 PHY models.

use std::collections::VecDeque;

use essiun_core::time::Tick;
use serde::{Deserialize, Serialize};

mod lan8742a;
pub use lan8742a::Lan8742a;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EthernetFrame {
    pub start: Tick,
    pub end: Tick,
    /// Destination address through payload, without preamble or FCS.
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PushError {
    Unplugged,
    InvalidLength(usize),
}

#[derive(Default, Clone, Debug, Serialize, Deserialize)]
pub struct EthernetPort {
    plugged: bool,
    rx: VecDeque<Vec<u8>>,
    transcript: Vec<EthernetFrame>,
}

impl EthernetPort {
    pub fn plugged(&self) -> bool {
        self.plugged
    }

    pub fn set_plugged(&mut self, plugged: bool) {
        self.plugged = plugged;
        if !plugged {
            self.rx.clear();
        }
    }

    /// Queue a host frame as supplied, without preamble or FCS.
    pub fn push(&mut self, data: Vec<u8>) -> Result<(), PushError> {
        if !self.plugged {
            return Err(PushError::Unplugged);
        }
        if !(14..=1518).contains(&data.len()) {
            return Err(PushError::InvalidLength(data.len()));
        }
        self.rx.push_back(data);
        Ok(())
    }

    /// The host sender must zero-pad to the wire minimum of 60 bytes before FCS.
    pub fn take_rx(&mut self) -> Option<Vec<u8>> {
        let mut frame = self.rx.pop_front()?;
        frame.resize(frame.len().max(60), 0);
        Some(frame)
    }

    pub fn record_tx(&mut self, frame: EthernetFrame) {
        if self.plugged {
            self.transcript.push(frame);
        }
    }

    pub fn transcript(&self) -> &[EthernetFrame] {
        &self.transcript
    }

    pub fn take_transcript(&mut self) -> Vec<EthernetFrame> {
        std::mem::take(&mut self.transcript)
    }

    pub fn valid(&self) -> bool {
        (self.plugged || self.rx.is_empty())
            && self.rx.iter().all(|data| (14..=1518).contains(&data.len()))
            // Firmware can disable padding or send oversized frames, so any length is possible.
            && self
                .transcript
                .iter()
                .all(|frame| frame.start <= frame.end)
    }
}
