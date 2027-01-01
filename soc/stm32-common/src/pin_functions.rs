//! Pin functions of the MODER / AFR multiplexer.

use crate::ip::gpio::{GpioPort, GpioPortInstance, reg};
use mimop::board_io::PinFunction;

/// `(pin, function, signals)` sorted by pin and function. Pins count 16 per
/// port from port A; the function is the AFR value or [`ANALOG`]. Every pin of
/// the package has an [`ANALOG`] entry, which may be empty.
pub type Signals = [(u8, u8, &'static [&'static str])];
/// Function number of the analog mode in [`Signals`].
pub const ANALOG: u8 = 16;

/// GPIO, the analog mode and the alternate functions of `pin`. Empty for a pin
/// that the package does not have.
pub fn functions(table: &Signals, pin: u8) -> Vec<PinFunction> {
    let rows = rows(table, pin);
    let analog = match rows.last() {
        None => return Vec::new(),
        Some((_, _, [])) => PinFunction::new(["Analog"]),
        Some((_, _, signals)) => PinFunction::new(signals.iter().copied()),
    };
    [PinFunction::new(["GPIO"]), analog]
        .into_iter()
        .chain(
            rows[..rows.len() - 1]
                .iter()
                .map(|(_, _, signals)| PinFunction::new(signals.iter().copied())),
        )
        .collect()
}

/// Bit mask over [`functions`] for the current mode of `pin`. 0 when AFR
/// selects a function without a signal on this pin.
pub fn selected<P: GpioPortInstance>(table: &Signals, port: &GpioPort<P>, pin: u8) -> u32 {
    let rows = rows(table, pin);
    if rows.is_empty() {
        return 0;
    }
    let bit = u32::from(pin % 16);
    match port.config(reg::MODER) >> (bit * 2) & 3 {
        0 | 1 => 1,
        3 => 2,
        _ => {
            let afr = port.config(if bit < 8 { reg::AFRL } else { reg::AFRH });
            let function = (afr >> (bit % 8 * 4) & 15) as u8;
            rows.iter()
                .position(|row| row.1 == function)
                .map_or(0, |index| 4 << index)
        }
    }
}

fn rows(table: &Signals, pin: u8) -> &Signals {
    let start = table.partition_point(|row| row.0 < pin);
    let end = table.partition_point(|row| row.0 <= pin);
    &table[start..end]
}

/// On the single-data-line I2S generations both directions use the SD alternate function.
pub fn i2s_af(
    table: &Signals,
    key: u16,
    signal: mimop::bus_component::BusSignal,
    id: u8,
) -> Option<u32> {
    use mimop::bus_component::BusSignal::*;
    let suffix = match signal {
        Ck => "CK",
        Ws => "WS",
        Sdout | Sdin => "SD",
        Mck => "MCK",
        _ => return None,
    };
    i2s_signal_af(table, key, id, suffix)
}

pub fn i2s_ext_af(
    table: &Signals,
    key: u16,
    signal: mimop::bus_component::BusSignal,
    id: u8,
) -> Option<u32> {
    use mimop::bus_component::BusSignal::*;
    if !matches!(signal, Sdin | Sdout) {
        return None;
    }
    i2s_signal_af(table, key, id, "ext_SD")
}

fn i2s_signal_af(table: &Signals, key: u16, id: u8, suffix: &str) -> Option<u32> {
    let digit = b'0'.checked_add(id)?;
    rows(table,u8::try_from(key).ok()?).iter().find(|r| r.2.iter().any(|name| {
        matches!(name.as_bytes(), [b'I',b'2',b'S',n,b'_',s @ ..] if *n == digit && s==suffix.as_bytes())
    })).map(|r| u32::from(r.1))
}

/// Qualify an externally driven clock edge using the package's AF table.
pub fn clock_input<P: GpioPortInstance>(
    table: &Signals,
    ports: &[GpioPort<P>],
    key: usize,
    signal: &str,
) -> bool {
    let Some(port) = ports.get(key / 16) else {
        return false;
    };
    let n = key % 16;
    if port.external_inputs()[n] != Some(true) || port.config(reg::MODER) >> (2 * n) & 3 != 2 {
        return false;
    }
    let af = port.config(if n < 8 { reg::AFRL } else { reg::AFRH }) >> (4 * (n % 8)) & 15;
    rows(table, key as u8)
        .iter()
        .any(|r| u32::from(r.1) == af && r.2.contains(&signal))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ip::gpio::GpioPortCapabilities;

    #[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
    struct Port;
    impl GpioPortInstance for Port {
        fn capabilities(self) -> GpioPortCapabilities {
            GpioPortCapabilities {
                moder: 0,
                ospeedr: 0,
                pupdr: 0,
                pads: 0xffff,
                brr: true,
            }
        }
    }

    static TABLE: &Signals = &[
        (25, 4, &["I2C1_SDA"]),
        (25, 5, &["I2S2_WS", "SPI2_NSS"]),
        (25, ANALOG, &[]),
        (26, ANALOG, &["ADC1_IN3"]),
    ];

    #[test]
    fn lists_the_modes_before_the_alternate_functions() {
        let names = |pin| {
            functions(TABLE, pin)
                .iter()
                .map(|f| f.signals.join("+"))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            names(25),
            ["GPIO", "Analog", "I2C1_SDA", "I2S2_WS+SPI2_NSS"]
        );
        assert_eq!(names(26), ["GPIO", "ADC1_IN3"]);
        assert!(names(24).is_empty());
    }

    #[test]
    fn selection_follows_moder_and_afr() {
        let mut port = GpioPort::new(Port);
        let mut select = |mode: u32, function: u32| {
            port.write(reg::MODER, mode << 18, u32::MAX);
            port.write(reg::AFRH, function << 4, u32::MAX);
            selected(TABLE, &port, 25)
        };
        assert_eq!(select(0, 4), 1);
        assert_eq!(select(1, 4), 1);
        assert_eq!(select(3, 4), 2);
        assert_eq!(select(2, 4), 4);
        assert_eq!(select(2, 5), 8);
        assert_eq!(select(2, 15), 0);
        assert_eq!(selected(TABLE, &port, 24), 0);
    }
}
