//! Full-speed device mode, slave FIFO interface (RM0383 §22.16,
//! RM0390 §31.15, RM0351 §47.15).
use mimop_core::usb::{Answer, Kind, Packet, Pid, Token, UsbDevicePort};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
mod registers;
use registers::*;
#[cfg(test)]
mod tests;
mod transfer;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Instance {
    F411Fs,
    F446Fs,
    L476Fs,
    H7Otg1,
    H7Otg2,
}
enum Sensing {
    NoVbusSens,
    Vbden,
}
struct Caps {
    cid: u32,
    endpoints: usize,
    words: u32,
    sensing: Sensing,
    phy: u32,
    gusbcfg_reset: u32,
}
impl Instance {
    fn caps(self) -> Caps {
        match self {
            Self::H7Otg1 | Self::H7Otg2 => Caps {
                cid: 0x2300,
                endpoints: 9,
                words: 1024,
                sensing: Sensing::Vbden,
                phy: PHYSEL,
                gusbcfg_reset: 0x1410,
            },
            Self::F411Fs => Caps {
                cid: 0x1200,
                endpoints: 4,
                words: 320,
                sensing: Sensing::NoVbusSens,
                phy: PHYSEL,
                gusbcfg_reset: 0x1440,
            },
            Self::F446Fs | Self::L476Fs => Caps {
                cid: 0x2000,
                endpoints: 6,
                words: 320,
                sensing: Sensing::Vbden,
                phy: PHYSEL,
                gusbcfg_reset: 0x1440,
            },
        }
    }
}
#[derive(Default, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Endpoint {
    ctl: u32,
    size: u32,
    int: u32,
    pid: Pid,
}
impl Endpoint {
    fn mps(&self, i: usize) -> u32 {
        if i == 0 {
            64 >> (self.ctl & 3)
        } else {
            (self.ctl & 2047).min(64)
        }
    }
    fn disable(&mut self) {
        self.ctl = (self.ctl & !EPENA) | NAKSTS;
    }
}
#[derive(Default, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Fifo {
    layout: u32,
    data: VecDeque<u32>,
}
impl Fifo {
    fn free(&self) -> u32 {
        (self.layout >> 16).saturating_sub(self.data.len() as u32)
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(bound(
    serialize = "[Fifo;N]: Serialize,[Endpoint;N]:Serialize",
    deserialize = "[Fifo;N]: Deserialize<'de>,[Endpoint;N]:Deserialize<'de>"
))]
pub struct Device<const N: usize = 6> {
    instance: Instance,
    connected: bool,
    vbus: bool,
    gotgctl: u32,
    gahbcfg: u32,
    gusbcfg: u32,
    gccfg: u32,
    pcgcctl: u32,
    gintsts: u32,
    gintmsk: u32,
    dcfg: u32,
    dctl: u32,
    dsts: u32,
    diepmsk: u32,
    doepmsk: u32,
    daintmsk: u32,
    diepempmsk: u32,
    rx_size: u32,
    status: VecDeque<u32>,
    rx: VecDeque<u32>,
    tx: [Fifo; N],
    input: [Endpoint; N],
    output: [Endpoint; N],
    status_address: Option<u8>,
    pending: Option<(usize, Kind, Packet)>,
    enumerating: bool,
}
impl Device {
    pub fn new(instance: Instance) -> Self {
        Self::build(instance)
    }
}
impl Device<9> {
    pub fn h7(instance: Instance) -> Self {
        Self::build(instance)
    }
}
impl<const N: usize> Device<N> {
    fn build(instance: Instance) -> Self {
        assert!(instance.caps().endpoints <= N);
        Self {
            instance,
            connected: false,
            vbus: false,
            gotgctl: 0,
            gahbcfg: 0,
            gusbcfg: instance.caps().gusbcfg_reset,
            gccfg: 0,
            pcgcctl: 0,
            gintsts: 0,
            gintmsk: 0,
            dcfg: 0x02200000,
            dctl: 0,
            dsts: 0,
            diepmsk: 0,
            doepmsk: 0,
            daintmsk: 0,
            diepempmsk: 0,
            rx_size: 512,
            status: Default::default(),
            rx: Default::default(),
            tx: std::array::from_fn(|_| Default::default()),
            input: std::array::from_fn(|_| Default::default()),
            output: std::array::from_fn(|_| Default::default()),
            status_address: None,
            pending: None,
            enumerating: false,
        }
    }
    pub fn set_link(&mut self, connected: bool, vbus: bool) {
        self.connected = connected;
        self.vbus = vbus;
        if !self.pull_up() {
            self.pending = None;
            self.status_address = None;
        }
    }
    fn session(&self) -> bool {
        match self.instance.caps().sensing {
            Sensing::NoVbusSens => {
                self.gccfg & NOVBUSSENS != 0 || self.vbus && self.gccfg & VBUSBSEN != 0
            }
            Sensing::Vbden => {
                if self.gotgctl & BVALOEN != 0 {
                    self.gotgctl & BVALOVAL != 0
                } else {
                    self.vbus && self.gccfg & VBDEN != 0
                }
            }
        }
    }
    fn flush_rx(&mut self) {
        self.rx.clear();
        self.status.clear();
    }
    fn reset_transfers(&mut self) {
        self.flush_rx();
        for f in &mut self.tx {
            f.data.clear();
        }
        self.input = std::array::from_fn(|_| Default::default());
        self.output = std::array::from_fn(|_| Default::default());
        self.pending = None;
        self.status_address = None;
        self.dcfg &= !DAD;
        self.dctl &= SDIS;
    }
}
impl<const N: usize> Device<N> {
    pub fn valid_for(&self, instance: Instance) -> bool {
        let caps = instance.caps();
        self.instance == instance
            && self.status.iter().all(|s| (s & 15) < caps.endpoints as u32)
            && self.rx.len() + self.status.len() <= caps.words as usize
            && self.tx.iter().all(|f| {
                f.data.len() <= caps.words as usize
                    && (f.layout >> 16) + (f.layout & 65535) <= caps.words
            })
            && self
                .pending
                .is_none_or(|(i, _, p)| i < caps.endpoints && p.valid())
    }
}
