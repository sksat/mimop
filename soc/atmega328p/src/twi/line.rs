use super::*;
use mimop::{
    board_io::{I2cResult, I2cTransfer, InputError},
    bus_component::{BusComponentSpec, BusSignal},
    components::{
        bus_wiring::PinWiring,
        i2c_bus::{External, I2cBus as Bus},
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
    pub(super) host: Option<External>,
    pub(super) reading: bool,
    results: VecDeque<I2cResult>,
    wired: Vec<(BusComponentSpec, u8)>,
}

impl AvrTwi {
    pub fn i2c_transfer(&mut self, x: I2cTransfer) -> Result<(), InputError> {
        x.validate()?;
        if x.bus != 0 {
            return Err(InputError::InvalidArgument("UNO has only I2C bus 0".into()));
        }
        self.line
            .bus
            .claim(Owner::External, 16_000_000, x.hz)
            .map_err(|e| InputError::Unsupported(e.into()))?;
        self.line.reading = x.write.is_empty() && x.read > 0;
        self.line.host = Some(External {
            request: x,
            output: I2cResult::default(),
            written: 0,
        });
        self.schedule(Event::Start);
        Ok(())
    }
    pub fn take_i2c_result(&mut self) -> Option<I2cResult> {
        self.line.results.pop_front()
    }
    pub(super) fn host_event(&mut self, event: Event) {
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
                    self.line.bus.exchange(event)
                }
            }
            _ if self.line.slave != Slave::Idle => self.slave_event(event),
            _ => self.line.bus.exchange(event),
        };
        let line = &mut *self.line;
        let host = line.host.as_mut().unwrap();
        if let Some(next) = host.advance(&mut line.reading, event, reply) {
            if self.twint {
                line.bus.hold(next)
            } else {
                self.schedule(next)
            }
        } else {
            line.bus.release();
            line.results.push_back(line.host.take().unwrap().output);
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
            || (self.bus.owner() == Some(Owner::External)) != self.host.is_some()
            || self
                .bus
                .port
                .routes()
                .iter()
                .any(|r| !r.linked || r.route.is_none())
            || self.results.iter().any(|r| r.bus != 0)
            || self.host.as_ref().is_some_and(|h| {
                let x = &h.request;
                x.validate().is_err()
                    || x.bus != 0
                    || h.output.bus != 0
                    || h.written > x.write.len()
                    || h.output.bytes.len() > x.read as usize
                    || h.output.acks.len() > x.write.len() + 2
                    || !self.bus.valid_relative_timing(16_000_000, x.hz)
                    || !match self.bus.phase() {
                        Some(Event::Address(addr, read)) => {
                            addr == x.address && read == self.reading
                        }
                        Some(Event::Write(b)) => {
                            !self.reading && h.written > 0 && x.write[h.written - 1] == b
                        }
                        Some(Event::Read) => self.reading && h.output.bytes.len() < x.read as usize,
                        Some(Event::Restart) => self.reading && x.restart && x.read > 0,
                        Some(Event::Start | Event::Stop) => true,
                        _ => false,
                    }
            })
        {
            return Err(StateError::InvalidState("AVR I2C participant".into()));
        }
        Ok(())
    }
    fn rebuild_caches(&mut self) {}
}
