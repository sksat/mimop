//! Components on the SPI and TWI pins. Pads are linear pin numbers.
use super::*;
use mimop::{
    bus_component::{BusComponentSpec, BusSignal},
    components::{
        bus_wiring::PinWiring,
        i2c_target::{I2cComponent, I2cHost, I2cPort, I2cRoute, I2cTarget},
        spi_target::{SpiComponent, SpiHost, SpiPort, SpiRoute, SpiTarget},
    },
};

const SCK: u8 = 5;
const MOSI: u8 = 3;
const MISO: u8 = 4;
const XCK: u8 = 19;
const TXD: u8 = 16;
const RXD: u8 = 15;
const SDA: u8 = 12;
const SCL: u8 = 13;

/// The SPI controller that USART0 is in master SPI mode.
const USART: u8 = 2;

fn port_name(pad: u8) -> String {
    match pad {
        0..=7 => format!("PB{pad}"),
        8..=14 => format!("PC{}", pad - 8),
        _ => format!("PD{}", pad - 15),
    }
}

impl<W: Wiring> PinWiring for Board<W> {
    type Pad = u8;
    fn wired(&self) -> &[(BusComponentSpec, u8)] {
        &self.system.wired
    }
    fn wired_mut(&mut self) -> &mut Vec<(BusComponentSpec, u8)> {
        &mut self.system.wired
    }
    fn instances(&self, spi: bool) -> Vec<u8> {
        if spi { vec![1, USART] } else { vec![1] }
    }
    fn instance_name(&self, spi: bool, id: u8) -> String {
        match (spi, id) {
            (false, _) => "I2C0",
            (_, USART) => "USART0",
            _ => "SPI0",
        }
        .into()
    }
    fn pad(&self, name: &str) -> Option<(u8, String)> {
        let pad = match name {
            "SDA" => SDA,
            "SCL" => SCL,
            _ => mimop::board_io::BoardSignals::pin_by_name(self, name)?,
        };
        Some((pad, port_name(pad)))
    }
    fn pad_key(pad: u8) -> u16 {
        pad.into()
    }
    fn route_label(&self, pad: u8, signal: BusSignal, id: u8) -> Option<String> {
        use BusSignal::*;
        if id == USART && matches!(signal, Sck | Mosi | Miso) {
            let on_pin = matches!((signal, pad), (Sck, XCK) | (Mosi, TXD) | (Miso, RXD));
            return on_pin.then(|| "USART".into());
        }
        match (signal, pad) {
            (Sck, SCK) | (Mosi, MOSI) | (Miso, MISO) => Some("SPI".into()),
            (Scl, SCL) | (Sda, SDA) => Some("TWI".into()),
            (Dc | Rst | Bl, _) => Some("GPIO".into()),
            _ => None,
        }
    }
    fn route_error(&self, pad: u8, signal: BusSignal, id: u8) -> Option<String> {
        use BusSignal::*;
        let output = self.system.gpio.output_enable_bitmask() >> pad & 1 != 0;
        match signal {
            Scl | Sda => None,
            Sck | Mosi | Miso if id == USART && !self.system.usart0.is_spi_master() => {
                Some("USART is not in master SPI mode".into())
            }
            Mosi if id == USART && !self.system.usart0.transmitter_enabled() => {
                Some("TXEN0 is off".into())
            }
            Miso if id == USART && !self.system.usart0.receiver_enabled() => {
                Some("RXEN0 is off".into())
            }
            Sck | Mosi | Miso
                if id != USART
                    && !(self.system.spi.is_enabled() && self.system.spi.is_master()) =>
            {
                Some("SPI is not an enabled master".into())
            }
            Miso => None,
            _ => (!output).then(|| "DDR selects an input".into()),
        }
    }
    fn wired_spi_port(&self, id: u8) -> &SpiPort {
        if id == USART {
            &self.system.usart0.port
        } else {
            &self.system.spi.port
        }
    }
    fn wired_i2c_port(&self, _: u8) -> &I2cPort {
        &self.system.twi.line.bus.port
    }
    fn attach_spi_routed(
        &mut self,
        id: u8,
        model: SpiComponent,
        cs: Option<u8>,
        sck: u8,
        mosi: Option<u8>,
        miso: Option<u8>,
    ) {
        let route = SpiRoute {
            sck: sck.into(),
            mosi: mosi.map(u16::from),
            miso: miso.map(u16::from),
        };
        let port = if id == USART {
            &mut self.system.usart0.port
        } else {
            &mut self.system.spi.port
        };
        port.attach_routed(model, cs.map(u16::from), route);
        self.system.observe_serial();
    }
    fn attach_i2c_routed(&mut self, _: u8, model: I2cComponent, scl: u8, sda: u8) {
        let port = &mut self.system.twi.line.bus.port;
        let route = I2cRoute {
            scl: scl.into(),
            sda: sda.into(),
        };
        port.attach_routed(model, route);
        port.refresh_links(|_| true);
    }
}

impl<W: Wiring> I2cHost for Board<W> {
    fn attach_i2c(&mut self, target: Box<dyn I2cTarget>) -> Result<usize, String> {
        self.attach_i2c_target(target)
    }
}

impl<W: Wiring> SpiHost for Board<W> {
    fn attach_spi(&mut self, target: Box<dyn SpiTarget>) -> Result<usize, String> {
        self.attach_spi_target(target)
    }
}
