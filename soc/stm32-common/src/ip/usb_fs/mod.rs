//! Single-buffer USB FS device (RM0008 §§23.4.1, 23.5.1–23.5.3).
use mimop_core::usb::{Answer, Kind, Packet, Pid, Token, UsbDevicePort};
use serde::{Deserialize, Serialize};
#[cfg(test)]
mod tests;
mod transfer;
const CNTR: u16 = 0x40;
const ISTR: u16 = 0x44;
const FNR: u16 = 0x48;
const DADDR: u16 = 0x4c;
const BTABLE: u16 = 0x50;
const PMA: u16 = 0x400;
const CTR: u16 = 1 << 15;
const PMAOVR: u16 = 1 << 14;
const WKUP: u16 = 1 << 12;
const SUSP: u16 = 1 << 11;
const RESET: u16 = 1 << 10;
const SOF: u16 = 1 << 9;
const DIR: u16 = 1 << 4;
const EF: u16 = 1 << 7;
const FRES: u16 = 1;
const PDWN: u16 = 2;
const RESUME: u16 = 1 << 4;
const CTR_RX: u16 = 1 << 15;
const DTOG_RX: u16 = 1 << 14;
const RX_VALID: u16 = 3 << 12;
const RX_NAK: u16 = 2 << 12;
const SETUP: u16 = 1 << 11;
const EP_TYPE: u16 = 3 << 9;
const CONTROL: u16 = 1 << 9;
const ISO: u16 = 2 << 9;
const EP_KIND: u16 = 1 << 8;
const CTR_TX: u16 = 1 << 7;
const DTOG_TX: u16 = 1 << 6;
const TX_VALID: u16 = 3 << 4;
const TX_NAK: u16 = 2 << 4;
const EA: u16 = 15;
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Device {
    clock: bool,
    connected: bool,
    ep: [u16; 8],
    cntr: u16,
    istr: u16,
    fnr: u16,
    daddr: u16,
    btable: u16,
    #[serde(with = "mimop_core::state::array")]
    ram: [u16; 256],
    pending: Option<(usize, Kind)>,
}
impl Default for Device {
    fn default() -> Self {
        Self {
            clock: false,
            connected: false,
            ep: [0; 8],
            cntr: FRES | PDWN,
            istr: 0,
            fnr: 0,
            daddr: 0,
            btable: 0,
            ram: [0; 256],
            pending: None,
        }
    }
}
fn capacity(count: u16) -> usize {
    let blocks = usize::from(count >> 10 & 31);
    if count & 0x8000 != 0 {
        32 * (blocks + 1)
    } else {
        2 * blocks
    }
}
impl Device {
    pub fn valid(&self) -> bool {
        self.btable & !0xfff8 == 0 && self.pending.is_none_or(|(i, _)| i < 8)
    }
    pub fn active(&self) -> bool {
        self.cntr & (FRES | PDWN) == 0
    }
    pub fn set_clock(&mut self, clock: bool) {
        self.clock = clock;
        if !clock {
            self.pending = None;
        }
    }
    pub fn set_link(&mut self, connected: bool) {
        self.connected = connected;
        if !connected {
            self.pending = None;
        }
    }
    fn flags(&self) -> u16 {
        for (i, e) in self.ep.iter().enumerate() {
            if e & (CTR_RX | CTR_TX) != 0 {
                return self.istr | CTR | i as u16 | if e & CTR_RX != 0 { DIR } else { 0 };
            }
        }
        self.istr
    }
    pub fn irq(&self) -> bool {
        self.flags() & self.cntr & 0xff00 != 0
    }
    pub fn read(&self, a: u16) -> Result<u16, &'static str> {
        if a & 3 != 0 {
            return Err("USB PMA/register alignment");
        }
        Ok(match a {
            0..=28 => self.ep[usize::from(a / 4)],
            CNTR => self.cntr,
            ISTR => self.flags(),
            FNR => self.fnr,
            DADDR => self.daddr,
            BTABLE => self.btable,
            PMA..=0x7fc => self.ram[usize::from((a - PMA) / 4)],
            _ => return Err("USB FS register"),
        })
    }
    pub fn write(&mut self, a: u16, v: u16) -> Result<(), &'static str> {
        if a & 3 != 0 {
            return Err("USB PMA/register alignment");
        }
        match a {
            0..=28 => {
                if v & EP_TYPE == ISO {
                    return Err("USB EPnR isochronous");
                }
                if v & (EP_TYPE | EP_KIND) == EP_KIND {
                    return Err("USB EPnR double buffer");
                }
                let ep = &mut self.ep[usize::from(a / 4)];
                *ep = (*ep & v & (CTR_RX | CTR_TX))
                    | ((*ep ^ v) & (DTOG_RX | RX_VALID | DTOG_TX | TX_VALID))
                    | (v & (EP_TYPE | EP_KIND | EA))
                    | (*ep & SETUP);
            }
            CNTR if v & RESUME != 0 => return Err("USB CNTR.RESUME"),
            CNTR => {
                self.cntr = v;
                if v & FRES != 0 {
                    self.ep = [0; 8];
                    self.istr = 0;
                    self.daddr = 0;
                    self.pending = None;
                }
            }
            ISTR => self.istr &= v,
            DADDR => self.daddr = v & 255,
            BTABLE => self.btable = v & 0xfff8,
            PMA..=0x7fc => self.ram[usize::from((a - PMA) / 4)] = v,
            _ => return Err("USB FS register"),
        }
        Ok(())
    }
    fn descriptor(&self, i: usize, rx: bool) -> Option<(usize, usize, u16)> {
        let slot = usize::from(self.btable) / 2 + 4 * i + if rx { 2 } else { 0 };
        let start = usize::from(*self.ram.get(slot)?) / 2;
        Some((slot + 1, start, *self.ram.get(slot + 1)?))
    }
}
