use crate::time::Tick;
use serde::{Deserialize, Serialize};
use std::{fmt, ops::RangeInclusive};

/// Host frame length in bytes, excluding preamble and FCS.
pub const FRAME_LENGTH: RangeInclusive<usize> = 14..=1518;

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

impl fmt::Display for PushError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unplugged => f.write_str("Ethernet cable is unplugged"),
            Self::InvalidLength(n) => {
                write!(f, "Ethernet frame has {n} bytes, expected {FRAME_LENGTH:?}")
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LostFrames {
    pub count: usize,
    pub first: Tick,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Link {
    pub mbps: u16,
}

/// The far end of the board's Ethernet cable.
pub trait EthernetHost {
    /// Active PHY mode, if a link has been established.
    fn link(&self) -> Option<Link> {
        None
    }
    fn cable_plugged(&self) -> bool;
    fn set_cable(&mut self, plugged: bool);
    /// Queue a frame for the wire. It is lost if the link is not up yet.
    fn push_frame(&mut self, data: Vec<u8>) -> Result<(), PushError>;
    /// Host frames that never reached a listening MAC since the last call.
    fn take_lost_frames(&mut self) -> Option<LostFrames>;
    /// Frames the firmware finished sending since the last call, in wire order.
    fn take_frames(&mut self) -> Vec<EthernetFrame>;
}
