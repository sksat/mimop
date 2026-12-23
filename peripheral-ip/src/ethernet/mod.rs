//! Host Ethernet frames and Clause 22 PHY models.

use std::collections::VecDeque;

pub use essiun_core::ethernet::{EthernetFrame, PushError};
use essiun_core::{
    ethernet::{FRAME_LENGTH, LostFrames},
    time::Tick,
};
use serde::{Deserialize, Serialize};

mod lan8742a;
pub use lan8742a::Lan8742a;

#[derive(Default, Clone, Debug, Serialize, Deserialize)]
pub struct EthernetPort {
    plugged: bool,
    rx: VecDeque<Vec<u8>>,
    transcript: Vec<EthernetFrame>,
    // Host reports are outside machine state and must not change saved bytes or schema.
    #[serde(skip)]
    lost: Option<LostFrames>,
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
        if !FRAME_LENGTH.contains(&data.len()) {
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

    pub fn record_lost(&mut self, now: Tick, n: usize) {
        if n != 0 {
            self.lost
                .get_or_insert(LostFrames {
                    count: 0,
                    first: now,
                })
                .count += n;
        }
    }

    pub fn take_lost_frames(&mut self) -> Option<LostFrames> {
        self.lost.take()
    }

    pub fn discard_rx(&mut self, now: Tick) {
        self.record_lost(now, self.rx.len());
        self.rx.clear();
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
            && self.rx.iter().all(|data| FRAME_LENGTH.contains(&data.len()))
            // Firmware can disable padding or send oversized frames, so any length is possible.
            && self
                .transcript
                .iter()
                .all(|frame| frame.start <= frame.end)
    }
}
