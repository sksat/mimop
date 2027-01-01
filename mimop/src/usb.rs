//! Virtual USB bus. Absolute virtual times count 12 MHz bit periods.
pub mod bus;
pub mod link;
pub use crate::components::usb_host::Transfer;
pub use bus::{Endpoint, Phase, Route, Speed};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Pid {
    #[default]
    Data0,
    Data1,
}
impl Pid {
    pub fn toggle(self) -> Self {
        match self {
            Self::Data0 => Self::Data1,
            Self::Data1 => Self::Data0,
        }
    }
}

/// Inline storage for control, interrupt and bulk data.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Payload<const N: usize> {
    #[serde(with = "crate::state::array")]
    data: [u8; N],
    len: u16,
}
impl<const N: usize> Default for Payload<N> {
    fn default() -> Self {
        Self {
            data: [0; N],
            len: 0,
        }
    }
}
impl<const N: usize> Payload<N> {
    pub fn new(bytes: &[u8]) -> Option<Self> {
        let mut p = Self::default();
        p.data.get_mut(..bytes.len())?.copy_from_slice(bytes);
        p.len = bytes.len() as u16;
        Some(p)
    }
    pub fn valid(&self) -> bool {
        self.data
            .get(self.len as usize..)
            .is_some_and(|s| s.iter().all(|&b| b == 0))
    }
    pub fn bytes(&self) -> &[u8] {
        &self.data[..usize::from(self.len).min(N)]
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireToken<const N: usize> {
    pub address: u8,
    pub ep: u8,
    pub kind: WireKind<N>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[allow(clippy::large_enum_variant)]
pub enum WireKind<const N: usize> {
    Setup(Pid, [u8; 8]),
    In,
    Out(Pid, Payload<N>),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[allow(clippy::large_enum_variant)]
pub enum WireAnswer<const N: usize> {
    Ack,
    Nak,
    Stall,
    Data(Pid, Payload<N>),
    Silent,
}

pub type Packet = Payload<64>;
pub type Kind = WireKind<64>;
pub type Answer = WireAnswer<64>;
pub type Token = WireToken<64>;

pub trait UsbDevicePort {
    fn speed(&self) -> Speed {
        Speed::Full
    }
    fn microframe(&mut self, at: u64, frame: u16, _index: u8) {
        self.sof(at, frame)
    }
    fn remote_wake(&self) -> bool {
        false
    }
    fn next_event(&self) -> Option<u64> {
        None
    }
    fn service(&mut self, _at: u64) {}
    fn valid_port(&self) -> bool {
        true
    }
    fn route(&mut self, route: Route) -> Option<&mut dyn UsbDevicePort>
    where
        Self: Sized,
    {
        (route == Route::Root).then_some(self)
    }
    fn transaction(&mut self, at: u64, e: Endpoint, t: bus::Token) -> bus::Answer {
        bus::exchange(self, at, e, t)
    }
    /// A complete, unacknowledged full-speed transaction. Bit 7 selects IN.
    /// Keep the large payload off the normal control and bulk packet path.
    fn iso(&mut self, _at: u64, _address: u8, _endpoint: u8, _data: &mut [u8]) -> Option<usize> {
        None
    }
    fn pull_up(&self) -> bool;
    fn bus_reset(&mut self, at: u64);
    fn sof(&mut self, at: u64, frame: u16);
    fn suspend(&mut self, at: u64);
    fn resume(&mut self, at: u64);
    /// True only when the entire exchange would be an unobservable NAK.
    /// Invalidated by any device or bus event.
    fn can_skip_nak(&self, _token: Token) -> bool {
        false
    }
    fn token(&mut self, at: u64, token: Token) -> Answer;
    /// Finish the exchange. A missing host ACK leaves IN data available.
    /// For OUT/SETUP the device's own ACK commits even if lost on the wire.
    fn handshake(&mut self, at: u64, ack: bool);
}
#[cfg(test)]
#[path = "usb_tests.rs"]
mod tests;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Status {
    #[default]
    Detached,
    Debounce,
    Reset,
    Enumerating,
    Ready,
    NoCdc,
    Malformed,
    Stalled,
}

pub const USB_PENDING: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BusEvent {
    Suspend,
    Resume,
    Reset,
    Crc,
    BitStuff,
    Timeout,
    Sequence,
}

/// Serial side of a single full-speed host. Queues survive disconnects.
pub trait UsbHost {
    fn bus_event(&mut self, _event: BusEvent) -> Result<(), &'static str> {
        Err("USB bus event unsupported by board")
    }
    fn submit(&mut self, _transfer: Transfer) -> Result<(), &'static str> {
        Err("raw USB unsupported by board")
    }
    fn result(&mut self) -> Option<Result<Vec<u8>, Status>> {
        None
    }
    fn configurations(&self) -> &[Vec<u8>] {
        &[]
    }

    fn cable_plugged(&self) -> bool;
    fn set_cable(&mut self, plugged: bool);
    /// Room for bytes that will be included in the next board snapshot.
    fn send_capacity(&self) -> usize;
    /// Queue a prefix, returning its length even before enumeration.
    fn send(&mut self, bytes: &[u8]) -> usize;
    fn receive(&mut self) -> Vec<u8>;
    fn set_dtr(&mut self, high: bool);
    fn status(&self) -> Status;
    fn extra_functions(&self) -> u8;
}
