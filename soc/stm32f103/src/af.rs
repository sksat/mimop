//! ADC pins and peripheral remapping (RM0008 Rev 21 §9.3, DS5319 Table 5).
use crate::{
    afio::{Afio, reg::MAPR},
    gpio::PortId,
    usart::UsartId,
};
use mimop::bus_component::BusSignal;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    Tx,
    Rx,
}

/// Logical route before the package bonding and GPIO mode checks.
pub fn route(port: PortId, pin: usize, signal: Signal, afio: &Afio) -> Option<UsartId> {
    use PortId::*;
    let map = afio.read(MAPR);
    let tx = pin.checked_sub(usize::from(signal == Signal::Rx))?;
    match (port, tx) {
        (A, 9) if map & 4 == 0 => Some(UsartId::One),
        (B, 6) if map & 4 != 0 => Some(UsartId::One),
        (A, 2) if map & 8 == 0 => Some(UsartId::Two),
        (D, 5) if map & 8 != 0 => Some(UsartId::Two),
        (B, 10) if map & 48 == 0 => Some(UsartId::Three),
        (C, 10) if map & 48 == 16 => Some(UsartId::Three),
        (D, 8) if map & 48 == 48 => Some(UsartId::Three),
        _ => None,
    }
}

/// CH1..4 before package bonding and SWJ ownership (RM0008 §§9.3.7–10).
pub fn timer_pins(id: crate::tim::TimId, afio: &Afio) -> [(PortId, usize); 4] {
    use crate::tim::TimId::*;
    use PortId::*;
    let map = afio.read(MAPR);
    match id {
        One if map >> 6 & 3 == 3 => [(E, 9), (E, 11), (E, 13), (E, 14)],
        One => [(A, 8), (A, 9), (A, 10), (A, 11)],
        Two => {
            let [a, b] = if map & 256 == 0 {
                [(A, 0), (A, 1)]
            } else {
                [(A, 15), (B, 3)]
            };
            let [c, d] = if map & 512 == 0 {
                [(A, 2), (A, 3)]
            } else {
                [(B, 10), (B, 11)]
            };
            [a, b, c, d]
        }
        Three => match map >> 10 & 3 {
            2 => [(B, 4), (B, 5), (B, 0), (B, 1)],
            3 => [(C, 6), (C, 7), (C, 8), (C, 9)],
            _ => [(A, 6), (A, 7), (B, 0), (B, 1)],
        },
        Four if map & (1 << 12) != 0 => [(D, 12), (D, 13), (D, 14), (D, 15)],
        Four => [(B, 6), (B, 7), (B, 8), (B, 9)],
    }
}

/// External ADC1/2 inputs bonded on LQFP48 (DS5319 Table 5).
pub const fn adc_pin(channel: u8) -> Option<(PortId, usize)> {
    match channel {
        0..=7 => Some((PortId::A, channel as usize)),
        8..=9 => Some((PortId::B, (channel - 8) as usize)),
        _ => None,
    }
}

/// RM0008 §9.3. Fixed SPI2 and I2C2 routes use the default label.
pub fn bus_remap(port: PortId, pin: usize, signal: BusSignal, instance: u8) -> Option<u32> {
    use BusSignal::*;
    use PortId::*;
    match (instance, port, pin, signal) {
        (1, A, 5, Sck) | (1, A, 6, Miso) | (1, A, 7, Mosi) => Some(0),
        (1, B, 3, Sck) | (1, B, 4, Miso) | (1, B, 5, Mosi) => Some(1),
        (2, B, 13, Sck) | (2, B, 14, Miso) | (2, B, 15, Mosi) => Some(0),
        (1, B, 6, Scl) | (1, B, 7, Sda) => Some(0),
        (1, B, 8, Scl) | (1, B, 9, Sda) => Some(1),
        (2, B, 10, Scl) | (2, B, 11, Sda) => Some(0),
        _ => None,
    }
}

pub(crate) fn bus_linked(
    afio: &Afio,
    port: PortId,
    pin: usize,
    mode: crate::gpio::PinMode,
    signal: BusSignal,
    instance: u8,
    slave: bool,
) -> Result<(), mimop::components::bus_wiring::RouteError> {
    use crate::gpio::PinMode::*;
    use BusSignal::*;
    use mimop::components::bus_wiring::RouteError::{Config, Invalid};
    let remap = bus_remap(port, pin, signal, instance).ok_or(Invalid)?;
    if afio.debug_drive(port, pin).is_some() {
        return Err(Config(match pin {
            3 => "owned by SWJ (JTDO)",
            4 => "owned by SWJ (NJTRST)",
            _ => "owned by SWJ (JTDI)",
        }));
    }
    let bit = u32::from(matches!(signal, Scl | Sda));
    let active = afio.read(MAPR) >> bit & 1;
    if instance == 1 && active != remap {
        return Err(Config(match (bit, active) {
            (0, 0) => "AFIO SPI1_REMAP=0 routes SPI1 to PA5/PA6/PA7",
            (0, _) => "AFIO SPI1_REMAP=1 routes SPI1 to PB3/PB4/PB5",
            (_, 0) => "AFIO I2C1_REMAP=0 routes I2C1 to PB6/PB7",
            _ => "AFIO I2C1_REMAP=1 routes I2C1 to PB8/PB9",
        }));
    }
    if slave {
        return match (signal, mode) {
            (Miso, OutputAf { .. }) | (Sck | Mosi, InputFloating | InputPull { .. }) => Ok(()),
            _ => Err(Config("slave requires SCK/MOSI inputs and MISO AF output")),
        };
    }
    match mode {
        OutputAf { .. } => Ok(()),
        InputFloating | InputPull { .. } if signal == Miso => Ok(()),
        // Analog mode disconnects the Schmitt trigger input (RM0008 §9.1.4).
        Analog if signal == Miso => Err(Config("analog mode has no digital input")),
        InputFloating => Err(Config("CNF/MODE=input floating, needs AF output")),
        InputPull { .. } => Err(Config("CNF/MODE=input pull, needs AF output")),
        Analog => Err(Config("CNF/MODE=analog, needs AF output")),
        OutputGp { .. } if signal == Miso => Err(Config(
            "CNF/MODE=GPIO output, needs digital input or AF output",
        )),
        Reserved if signal == Miso => Err(Config(
            "CNF/MODE=reserved, needs digital input or AF output",
        )),
        OutputGp { .. } => Err(Config("CNF/MODE=GPIO output, needs AF output")),
        Reserved => Err(Config("CNF/MODE=reserved, needs AF output")),
    }
}

pub(crate) fn timer_drives(
    id: crate::tim::TimId,
    afio: &Afio,
) -> impl Iterator<Item = (PortId, usize)> {
    use PortId::*;
    let extra = match afio.read(MAPR) >> 6 & 3 {
        1 => [(A, 7), (B, 0), (B, 1)],
        3 => [(E, 8), (E, 10), (E, 12)],
        _ => [(B, 13), (B, 14), (B, 15)],
    };
    timer_pins(id, afio).into_iter().chain(
        extra
            .into_iter()
            .take(if id == crate::tim::TimId::One { 3 } else { 0 }),
    )
}
