use super::*;
use mimop::{
    board_io::{I2cResult, I2cTransfer, InputError},
    bus_component::{BusComponentSpec, BusSignal},
    components::{
        bus_wiring::PinWiring,
        i2c_bus::{HostMaster, I2cBus as Bus},
        i2c_target::{I2cComponent, I2cPort, I2cRoute},
        spi_target::{SpiComponent, SpiPort},
    },
};
use std::collections::VecDeque;

#[derive(Debug, Default, Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct Line {
    pub(super) slave: Slave,
    pub(super) action_cycles: Option<u32>,
    pub(super) bus: Bus,
    pub(super) hosts: Vec<HostMaster>,
    results: VecDeque<I2cResult>,
    wired: Vec<(BusComponentSpec, u8)>,
}

impl AvrTwi {
    pub(crate) fn set_clock(&mut self, hz: u32) {
        let old = self.clock;
        self.clock = hz;
        if old != hz
            && self.line.bus.owner() == Some(Owner::External)
            && let Some(event) = self.line.bus.phase()
        {
            let left = self.countdown;
            self.claim_host(self.line.hosts[0].transfer.request.hz);
            if left == u64::MAX {
                self.line.bus.hold(event);
            } else {
                self.schedule(event);
                self.countdown = self
                    .countdown
                    .min(crate::system::clock::rescale(left, old, hz));
            }
        }
    }

    pub fn i2c_transfer(&mut self, x: I2cTransfer) -> Result<(), InputError> {
        x.validate()?;
        if x.bus != 0 {
            return Err(InputError::InvalidArgument("UNO has only I2C bus 0".into()));
        }
        if self.line.bus.owner().is_none() {
            self.claim_host(x.hz);
        } else if !self.starting() {
            return Err(InputError::Unsupported("I2C bus busy".into()));
        }
        self.line.hosts.push(HostMaster::new(x));
        self.schedule(Event::Start);
        Ok(())
    }
    // §22.4. A participant stops contributing to SCL after its first
    // recessive bit. Host transfers specify frequency only, so use equal halves.
    pub(super) fn synchronize(&mut self, event: Event) {
        let owner = self.line.bus.owner().unwrap();
        if owner == Owner::External && self.line.hosts.len() == 1 {
            let hz = self.line.hosts[0].transfer.request.hz;
            if !self.line.bus.valid_relative_timing(self.clock, hz) {
                self.claim_host(hz);
            }
            return;
        }
        let avr = (owner == Owner::Controller(0)).then_some((event, self.period()));
        let drivers = || {
            self.line
                .hosts
                .iter()
                .map(|h| (h.next, self.clock.div_ceil(h.transfer.request.hz)))
                .chain(avr)
        };
        let byte = |e| match e {
            Event::Address(a, r) => a << 1 | u8::from(r),
            Event::Write(b) => b,
            _ => 0,
        };
        let clocks = match event {
            Event::Ack(_) => return,
            Event::Address(..) | Event::Write(_) | Event::Read => 9,
            _ => 1,
        };
        let winning = drivers().map(|(e, _)| byte(e)).min().unwrap();
        let mut total = 0;
        for bit in 0..clocks {
            let mut shortest = u32::MAX;
            let mut longest = 0;
            for (e, period) in drivers() {
                if (byte(e) ^ winning).leading_zeros() >= bit {
                    shortest = shortest.min(period);
                    longest = longest.max(period);
                }
            }
            total += shortest + longest;
        }
        self.line.bus.release();
        self.line.bus.claim(owner, total, 2 * clocks).unwrap();
    }

    pub(super) fn starting(&self) -> bool {
        self.line.bus.phase() == Some(Event::Start)
            && self.line.bus.next_event() == Some(self.countdown)
    }
    fn claim_host(&mut self, hz: u32) {
        self.line.bus.release();
        self.line
            .bus
            .claim(Owner::External, self.clock, hz)
            .unwrap();
    }
    pub(super) fn advance_hosts(&mut self, event: Event, reply: Reply) {
        let line = &mut *self.line;
        line.hosts.retain_mut(|h| {
            if h.advance(event, reply) {
                true
            } else {
                line.results
                    .push_back(std::mem::take(&mut h.transfer.output));
                false
            }
        });
    }
    pub(super) fn winner(&mut self, first: Event) -> Option<Event> {
        match self
            .line
            .hosts
            .iter()
            .try_fold(first, |a, h| a.arbitrate(h.next))
        {
            Ok(e) => Some(e),
            Err(msg) => {
                eprintln!("warning: {msg}");
                self.abort();
                if self.enabled() {
                    self.signal(0)
                }
                None
            }
        }
    }
    pub(super) fn compete(&mut self, event: Event, model: &mut dyn I2cBus) {
        let Some(wire) = self.winner(event) else {
            return;
        };
        if event != wire {
            self.claim_host(
                self.line
                    .hosts
                    .iter()
                    .find(|h| h.next == wire)
                    .unwrap()
                    .transfer
                    .request
                    .hz,
            );
            self.host_event(wire, model);
            if self.twint {
                self.status += 8;
            } else {
                self.signal(0x38);
            }
        } else {
            self.master_event(event, model);
        }
    }
    pub fn take_i2c_result(&mut self) -> Option<I2cResult> {
        self.line.results.pop_front()
    }
    pub(super) fn host_event(&mut self, event: Event, model: &mut dyn I2cBus) {
        let reply = match event {
            Event::Start | Event::Restart | Event::Stop => {
                self.line.bus.exchange(event);
                self.slave_event(event)
            }
            Event::Address(..) => {
                let response = self.slave_event(event);
                if response == Reply::Ack {
                    response
                } else {
                    self.exchange(event, model, true)
                }
            }
            _ if self.line.slave != Slave::Idle => self.slave_event(event),
            _ => self.exchange(event, model, self.host_ack()),
        };
        self.advance_hosts(event, reply);
        if let Some(h) = self.line.hosts.first() {
            let Some(next) = self.winner(h.next) else {
                return;
            };
            if self.twint && self.status != 0x38 {
                self.line.bus.hold(next)
            } else {
                self.schedule(next)
            }
        } else {
            self.line.bus.release();
        }
    }
}

impl PinWiring for Line {
    type Pad = u16;
    fn wired(&self) -> &[(BusComponentSpec, u8)] {
        &self.wired
    }
    fn wired_mut(&mut self) -> &mut Vec<(BusComponentSpec, u8)> {
        &mut self.wired
    }
    fn instances(&self, spi: bool) -> Vec<u8> {
        if spi { vec![] } else { vec![1] }
    }
    fn instance_name(&self, _: bool, _: u8) -> String {
        "I2C0".into()
    }
    fn pad(&self, name: &str) -> Option<(u16, String)> {
        match name {
            "A4" | "PC4" | "SDA" => Some((4, "PC4".into())),
            "A5" | "PC5" | "SCL" => Some((5, "PC5".into())),
            _ => None,
        }
    }
    fn route_error(&self, _: u16, _: BusSignal, _: u8) -> Option<String> {
        None
    }
    fn route_label(&self, pad: u16, s: BusSignal, _: u8) -> Option<String> {
        matches!((s, pad), (BusSignal::Sda, 4) | (BusSignal::Scl, 5)).then(|| "TWI".into())
    }
    fn pad_key(pad: u16) -> u16 {
        pad
    }
    fn wired_spi_port(&self, _: u8) -> &SpiPort {
        unreachable!()
    }
    fn wired_i2c_port(&self, _: u8) -> &I2cPort {
        &self.bus.port
    }
    fn attach_spi_routed(
        &mut self,
        _: u8,
        _: SpiComponent,
        _: Option<u16>,
        _: u16,
        _: Option<u16>,
        _: Option<u16>,
    ) {
        unreachable!()
    }
    fn attach_i2c_routed(&mut self, _: u8, model: I2cComponent, scl: u16, sda: u16) {
        self.bus.port.attach_routed(model, I2cRoute { scl, sda });
        self.bus.port.refresh_links(|_| true);
    }
}

impl mimop::state::RestoreState for Line {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        use mimop::state::StateError;
        self.bus.validate_restored()?;
        self.validate_wired().map_err(StateError::InvalidState)?;
        if self.bus.owner() == Some(Owner::Controller(1))
            || (self.bus.owner() == Some(Owner::External) && self.hosts.is_empty())
            || (self.bus.owner().is_none() && !self.hosts.is_empty())
            || self
                .bus
                .port
                .routes()
                .iter()
                .any(|r| !r.linked || r.route.is_none())
            || self.results.iter().any(|r| r.bus != 0)
            || self.hosts.iter().any(|host| {
                let h = &host.transfer;
                let x = &h.request;
                x.validate().is_err()
                    || x.bus != 0
                    || h.output.bus != 0
                    || h.written > x.write.len()
                    || h.output.bytes.len() > x.read as usize
                    || h.output.acks.len() > x.write.len() + 2
                    || !match host.next {
                        Event::Address(addr, read) => addr == x.address && read == host.reading,
                        Event::Write(b) => {
                            !host.reading && h.written > 0 && x.write[h.written - 1] == b
                        }
                        Event::Read => host.reading && h.output.bytes.len() < x.read as usize,
                        Event::Restart => host.reading && x.restart && x.read > 0,
                        Event::Start | Event::Stop | Event::Ack(_) => true,
                    }
            })
        {
            return Err(StateError::InvalidState("AVR I2C participant".into()));
        }
        Ok(())
    }
    fn rebuild_caches(&mut self) {}
}
