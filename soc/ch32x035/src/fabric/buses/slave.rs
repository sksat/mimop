//! Slave address recognition and clock stretching (RM §§15.4–8).
use super::*;
use mimop::{
    board_io::{I2cResult, I2cTransfer},
    components::i2c_bus::{HostMaster, Owner},
};

#[derive(Default, Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(super) struct Slave {
    pub(super) own: [u32; 2],
    pub(super) host: Option<Box<HostMaster>>,
    results: std::collections::VecDeque<I2cResult>,
    selected: bool,
    low: bool,
    ten: bool,
    pub(super) stop_seen: bool,
    pub(super) pec: u8,
    pub(super) defer_pec: bool,
}

impl Fabric {
    pub(crate) fn host_i2c(&mut self, x: I2cTransfer) -> Result<(), InputError> {
        x.validate()?;
        if x.bus != 1 || self.buses.event.is_some() || self.buses.status & 1 != 0 {
            return Err(InputError::Unsupported("I2C1 unavailable".into()));
        }
        self.buses
            .i2c
            .claim(Owner::External, (48000000 / self.div()) as u32, x.hz)
            .map_err(|e| InputError::Unsupported(e.into()))?;
        self.buses.slave.host = Some(Box::new(HostMaster::new(x)));
        self.buses.i2c.schedule(self.cycles, Event::Start);
        self.due = self.deadline();
        Ok(())
    }
    pub(crate) fn i2c_result(&mut self) -> Option<I2cResult> {
        self.buses.slave.results.pop_front()
    }
}
impl Buses {
    pub(super) fn check_pec_now(&mut self) -> bool {
        self.cr & 0x1020 == 0x1020 && !std::mem::take(&mut self.slave.defer_pec)
    }
    pub(super) fn pec_byte(&mut self, b: u8) {
        if self.cr & 32 == 0 {
            return;
        }
        self.slave.pec ^= b;
        for _ in 0..8 {
            self.slave.pec = (self.slave.pec << 1) ^ if self.slave.pec & 128 == 0 { 0 } else { 7 };
        }
    }
    fn address_match(&mut self, read: bool, extra: u32) -> Reply {
        self.slave.selected = true;
        self.status = 2 | extra | u32::from(read) << 2;
        self.sr = (self.sr & !132) | 2;
        self.seen = false;
        Reply::Ack
    }
    fn slave_reply(&mut self, e: Event, enabled: bool) -> Reply {
        match e {
            Event::Start | Event::Restart => {
                if e == Event::Start {
                    self.slave.pec = 0;
                    self.slave.ten = false;
                }
                self.slave.selected = false;
                self.slave.low = false;
                if enabled && self.cr & 1 != 0 {
                    self.status = 2;
                }
                Reply::Ack
            }
            Event::Address(a, read) => {
                if !enabled || self.cr & 0x401 != 0x401 {
                    return Reply::Nack;
                }
                let [own, second] = self.slave.own;
                self.pec_byte(a << 1 | u8::from(read));
                if a == 0x61 && self.cr & 16 != 0 {
                    return self.address_match(read, 0);
                }
                if a == 0 {
                    if !read && self.cr & 64 != 0 {
                        return self.address_match(false, 16);
                    }
                } else if own & 0x8000 != 0 && a == 0x78 | ((own >> 8) as u8 & 3) {
                    if !read {
                        self.slave.low = true;
                        return Reply::Ack;
                    }
                    if self.slave.ten {
                        return self.address_match(true, 0);
                    }
                } else if own & 0x8000 == 0 && a == (own as u8 >> 1) {
                    return self.address_match(read, 0);
                } else if second & 1 != 0 && a == second as u8 >> 1 {
                    return self.address_match(read, 128);
                }
                Reply::Nack
            }
            Event::Write(b) => {
                self.pec_byte(b);
                if self.slave.low {
                    self.slave.low = false;
                    if b != self.slave.own[0] as u8 {
                        return Reply::Nack;
                    }
                    self.slave.ten = true;
                    return self.address_match(false, 0);
                }
                if self.cr & 1024 == 0 {
                    return Reply::Nack;
                }
                if self.check_pec_now() {
                    self.cr &= !4096;
                    if self.slave.pec != 0 {
                        self.sr |= 4096;
                        return Reply::Nack;
                    }
                }
                if self.sr & 64 != 0 {
                    self.sr |= 2048;
                } else {
                    self.data = b;
                    self.sr |= 64;
                }
                Reply::Ack
            }
            Event::Read => {
                let byte = if self.cr & 0x1020 == 0x1020 && self.sr & 128 != 0 {
                    self.cr &= !4096;
                    self.slave.pec
                } else {
                    if self.sr & 128 != 0 {
                        self.sr |= 2048;
                    }
                    self.data
                };
                self.pec_byte(byte);
                self.sr |= 128;
                Reply::Byte(byte)
            }
            Event::Ack(ack) => {
                if !ack {
                    self.sr = self.sr & !128 | 1024;
                }
                Reply::Ack
            }
            Event::Stop => {
                if self.slave.selected {
                    self.sr |= 16;
                }
                self.status = 0;
                self.slave.selected = false;
                self.cr &= !4096;
                Reply::Ack
            }
        }
    }
    pub(super) fn host_events(&mut self, now: u64, enabled: bool) {
        while let Some(event) = self.i2c.take_due(now) {
            let reply = self.slave_reply(event, enabled);
            let host = self.slave.host.as_mut().unwrap();
            if !host.advance(event, reply) {
                self.i2c.release();
                self.slave
                    .results
                    .push_back(self.slave.host.take().unwrap().transfer.output);
                break;
            }
            let next = host.next;
            if self.cr & 128 == 0
                && (self.sr & 2 != 0
                    || next == Event::Read && self.sr & 128 != 0 && self.cr & 4096 == 0
                    || matches!(next, Event::Write(_)) && self.sr & 64 != 0)
            {
                self.i2c.hold(next);
            } else {
                self.i2c.schedule(now, next);
            }
        }
    }
}

// RM §§15.4–9. Bus clock follows the longest low and shortest high phase.
#[test]
fn arp_alert_and_peer_clock() {
    let mut s = crate::System::default();
    s.bus.access(0x4002101c, 4, Some(I2C)).unwrap();
    s.bus.access(0x4000541c, 2, Some(10)).unwrap();
    s.bus.access(0x40005400, 2, Some(0x411)).unwrap();
    s.i2c_peer_clock(Some((15, 3))).unwrap();
    assert_eq!(s.bus.buses.bit_period(), 18);
    assert_eq!(
        s.bus.buses.slave_reply(Event::Address(0x61, false), true),
        Reply::Ack
    );
    s.smbus_alert(true).unwrap();
    assert_ne!(s.bus.access(0x40005414, 2, None).unwrap() & 0x8000, 0);
    s.bus.access(0x40005414, 2, Some(0x7fff)).unwrap();
    assert_eq!(s.bus.access(0x40005414, 2, None).unwrap() & 0x8000, 0);
}
