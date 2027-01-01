//! Pin functions and their AFIO remapping (DS5319 Table 5, RM0008 Rev 21 §9.3).

use crate::{
    afio::reg::MAPR,
    bus::Stm32f103Bus,
    gpio::{PinMode, PortId},
    rcc::{
        bit::{BDCR_LSEON, CR_HSEON},
        reg::{APB1ENR, APB2ENR, BDCR, CFGR, CR},
    },
    tim::TimId,
    usart::UsartId,
};
use mimop::board_io::PinFunction;
use mimop_stm32_common::ip::{tim, usart};

/// `(pin, signals, mask, value)`: the signals reach the pin while
/// `MAPR & mask == value`. Pins count 16 per port from port A.
type Route = (u8, &'static [&'static str], u32, u32);

const SPI1: u32 = 1;
const I2C1: u32 = 1 << 1;
const USART1: u32 = 1 << 2;
const USART2: u32 = 1 << 3;
const USART3: u32 = 3 << 4;
const TIM1: u32 = 3 << 6;
const TIM2_LOW: u32 = 1 << 8;
const TIM2_HIGH: u32 = 1 << 9;
const TIM3: u32 = 3 << 10;
const TIM4: u32 = 1 << 12;
const CAN: u32 = 3 << 13;

const A: u8 = 0;
const B: u8 = 16;
const C: u8 = 32;
const D: u8 = 48;

/// Alternate functions with an output or bus role, sorted by pin.
#[rustfmt::skip]
static ROUTES: &[Route] = &[
    (A, &["TIM2_CH1", "TIM2_ETR"], TIM2_LOW, 0),
    (A, &["USART2_CTS"], USART2, 0),
    (A + 1, &["TIM2_CH2"], TIM2_LOW, 0),
    (A + 1, &["USART2_RTS"], USART2, 0),
    (A + 2, &["TIM2_CH3"], TIM2_HIGH, 0),
    (A + 2, &["USART2_TX"], USART2, 0),
    (A + 3, &["TIM2_CH4"], TIM2_HIGH, 0),
    (A + 3, &["USART2_RX"], USART2, 0),
    (A + 4, &["SPI1_NSS"], SPI1, 0),
    (A + 4, &["USART2_CK"], USART2, 0),
    (A + 5, &["SPI1_SCK"], SPI1, 0),
    (A + 6, &["SPI1_MISO"], SPI1, 0),
    (A + 6, &["TIM1_BKIN"], TIM1, 1 << 6),
    (A + 6, &["TIM3_CH1"], TIM3, 0),
    (A + 7, &["SPI1_MOSI"], SPI1, 0),
    (A + 7, &["TIM1_CH1N"], TIM1, 1 << 6),
    (A + 7, &["TIM3_CH2"], TIM3, 0),
    (A + 8, &["RCC_MCO"], 0, 0),
    (A + 8, &["TIM1_CH1"], 1 << 7, 0),
    (A + 8, &["USART1_CK"], 0, 0),
    (A + 9, &["TIM1_CH2"], 1 << 7, 0),
    (A + 9, &["USART1_TX"], USART1, 0),
    (A + 10, &["TIM1_CH3"], 1 << 7, 0),
    (A + 10, &["USART1_RX"], USART1, 0),
    (A + 11, &["CAN_RX"], CAN, 0),
    (A + 11, &["TIM1_CH4"], 1 << 7, 0),
    (A + 11, &["USART1_CTS"], 0, 0),
    (A + 11, &["USB_DM"], 0, 0),
    (A + 12, &["CAN_TX"], CAN, 0),
    (A + 12, &["TIM1_ETR"], 1 << 7, 0),
    (A + 12, &["USART1_RTS"], 0, 0),
    (A + 12, &["USB_DP"], 0, 0),
    (A + 13, &["SYS_JTMS-SWDIO"], 0, 0),
    (A + 14, &["SYS_JTCK-SWCLK"], 0, 0),
    (A + 15, &["SPI1_NSS"], SPI1, SPI1),
    (A + 15, &["SYS_JTDI"], 0, 0),
    (A + 15, &["TIM2_CH1", "TIM2_ETR"], TIM2_LOW, TIM2_LOW),
    (B, &["TIM1_CH2N"], TIM1, 1 << 6),
    (B, &["TIM3_CH3"], 1 << 10, 0),
    (B + 1, &["TIM1_CH3N"], TIM1, 1 << 6),
    (B + 1, &["TIM3_CH4"], 1 << 10, 0),
    (B + 3, &["SPI1_SCK"], SPI1, SPI1),
    (B + 3, &["SYS_JTDO-TRACESWO"], 0, 0),
    (B + 3, &["TIM2_CH2"], TIM2_LOW, TIM2_LOW),
    (B + 4, &["SPI1_MISO"], SPI1, SPI1),
    (B + 4, &["SYS_NJTRST"], 0, 0),
    (B + 4, &["TIM3_CH1"], TIM3, 2 << 10),
    (B + 5, &["I2C1_SMBA"], 0, 0),
    (B + 5, &["SPI1_MOSI"], SPI1, SPI1),
    (B + 5, &["TIM3_CH2"], TIM3, 2 << 10),
    (B + 6, &["I2C1_SCL"], I2C1, 0),
    (B + 6, &["TIM4_CH1"], TIM4, 0),
    (B + 6, &["USART1_TX"], USART1, USART1),
    (B + 7, &["I2C1_SDA"], I2C1, 0),
    (B + 7, &["TIM4_CH2"], TIM4, 0),
    (B + 7, &["USART1_RX"], USART1, USART1),
    (B + 8, &["CAN_RX"], CAN, 2 << 13),
    (B + 8, &["I2C1_SCL"], I2C1, I2C1),
    (B + 8, &["TIM4_CH3"], TIM4, 0),
    (B + 9, &["CAN_TX"], CAN, 2 << 13),
    (B + 9, &["I2C1_SDA"], I2C1, I2C1),
    (B + 9, &["TIM4_CH4"], TIM4, 0),
    (B + 10, &["I2C2_SCL"], 0, 0),
    (B + 10, &["TIM2_CH3"], TIM2_HIGH, TIM2_HIGH),
    (B + 10, &["USART3_TX"], USART3, 0),
    (B + 11, &["I2C2_SDA"], 0, 0),
    (B + 11, &["TIM2_CH4"], TIM2_HIGH, TIM2_HIGH),
    (B + 11, &["USART3_RX"], USART3, 0),
    (B + 12, &["I2C2_SMBA"], 0, 0),
    (B + 12, &["SPI2_NSS"], 0, 0),
    (B + 12, &["TIM1_BKIN"], TIM1, 0),
    (B + 12, &["USART3_CK"], USART3, 0),
    (B + 13, &["SPI2_SCK"], 0, 0),
    (B + 13, &["TIM1_CH1N"], TIM1, 0),
    (B + 13, &["USART3_CTS"], 1 << 5, 0),
    (B + 14, &["SPI2_MISO"], 0, 0),
    (B + 14, &["TIM1_CH2N"], TIM1, 0),
    (B + 14, &["USART3_RTS"], 1 << 5, 0),
    (B + 15, &["SPI2_MOSI"], 0, 0),
    (B + 15, &["TIM1_CH3N"], TIM1, 0),
    (C + 13, &["RTC_OUT", "RTC_TAMPER"], 0, 0),
    (C + 14, &["RCC_OSC32_IN"], 0, 0),
    (C + 15, &["RCC_OSC32_OUT"], 0, 0),
    (D, &["RCC_OSC_IN"], 0, 0),
    (D + 1, &["RCC_OSC_OUT"], 0, 0),
];

fn routes(pin: u8) -> &'static [Route] {
    let start = ROUTES.partition_point(|route| route.0 < pin);
    let end = ROUTES.partition_point(|route| route.0 <= pin);
    &ROUTES[start..end]
}

/// ADC1 and ADC2 share their pins.
fn adc_channel(pin: u8) -> Option<u8> {
    match pin {
        0..8 => Some(pin),
        16..18 => Some(pin - 8),
        _ => None,
    }
}

/// GPIO, the analog mode and the alternate functions of a bonded pin.
pub(crate) fn functions(pin: u8) -> Vec<PinFunction> {
    let analog = match adc_channel(pin) {
        Some(channel) => {
            PinFunction::new([format!("ADC1_IN{channel}"), format!("ADC2_IN{channel}")])
        }
        None => PinFunction::new(["Analog"]),
    };
    [PinFunction::new(["GPIO"]), analog]
        .into_iter()
        .chain(
            routes(pin)
                .iter()
                .map(|route| PinFunction::new(route.1.iter().copied())),
        )
        .collect()
}

fn clocked(bus: &Stm32f103Bus, signal: &str) -> bool {
    let (register, bits) = match signal.split('_').next().unwrap_or_default() {
        "TIM1" => (APB2ENR, 1 << 11),
        "SPI1" => (APB2ENR, 1 << 12),
        "USART1" => (APB2ENR, 1 << 14),
        "TIM2" => (APB1ENR, 1),
        "TIM3" => (APB1ENR, 1 << 1),
        "TIM4" => (APB1ENR, 1 << 2),
        "SPI2" => (APB1ENR, 1 << 14),
        "USART2" => (APB1ENR, 1 << 17),
        "USART3" => (APB1ENR, 1 << 18),
        "I2C1" => (APB1ENR, 1 << 21),
        "I2C2" => (APB1ENR, 1 << 22),
        "USB" => (APB1ENR, 1 << 23),
        "CAN" => (APB1ENR, 1 << 25),
        // CFGR.MCO selects the clock output; 0 disables it.
        "RCC" => (CFGR, 7 << 24),
        _ => return false,
    };
    bus.rcc().read(register) & bits != 0
}

/// Whether a pin in input mode carries `signal`. RX and MISO always use the
/// input buffer; the others depend on the peripheral's configuration.
fn works_as_input(bus: &Stm32f103Bus, signal: &str) -> bool {
    let (peripheral, role) = signal.split_once('_').unwrap_or((signal, ""));
    let number = |prefix: &str| peripheral.strip_prefix(prefix)?.parse::<usize>().ok();
    if matches!(role, "RX" | "MISO") {
        return true;
    }
    if let (Some(n), "CTS") = (number("USART"), role) {
        let cr3 = bus.usart(UsartId::ALL[n - 1]).config(usart::reg::CR3);
        return cr3.is_some_and(|value| value & usart::bit::CR3_CTSE != 0);
    }
    if let (Some(n), "ETR") = (number("TIM"), role) {
        // SMCR.ECE, or the ETRF trigger (TS = 7) with a slave mode.
        let smcr = bus.timer(TimId::ALL[n - 1]).peek(tim::reg::SMCR);
        return smcr & 1 << 14 != 0 || smcr >> 4 & 7 == 7 && smcr & 7 != 0;
    }
    if let (Some(n), "BKIN") = (number("TIM"), role) {
        // BDTR.BKE.
        return bus.timer(TimId::ALL[n - 1]).peek(tim::reg::BDTR) & 1 << 12 != 0;
    }
    let channel = role.strip_prefix("CH").and_then(|c| c.parse::<u32>().ok());
    if let (Some(n), Some(channel)) = (number("TIM"), channel) {
        let timer = bus.timer(TimId::ALL[n - 1]);
        let (register, shift) = if channel < 3 {
            (tim::reg::CCMR1, (channel - 1) * 8)
        } else {
            (tim::reg::CCMR2, (channel - 3) * 8)
        };
        // The encoder modes (SMS = 1..=3) and the triggers TI1F_ED, TI1FP1 and
        // TI2FP2 (TS = 4..=6) take the input whatever CCxS is.
        let smcr = timer.peek(tim::reg::SMCR);
        let trigger = match (smcr & 7, smcr >> 4 & 7) {
            (1..=3, _) => channel < 3,
            (4.., 4 | 5) => channel == 1,
            (4.., 6) => channel == 2,
            _ => false,
        };
        return trigger || timer.peek(register) >> shift & 3 != 0;
    }
    false
}

/// The F1 has no function number per pin: CRL / CRH connect the pin to every
/// peripheral that AFIO routes to it, so this marks those with a running clock.
pub(crate) fn selected(bus: &Stm32f103Bus, port: PortId, pin: u8) -> u32 {
    let bit = usize::from(pin % 16);
    let mark = |test: &dyn Fn(&str) -> bool| {
        routes(pin)
            .iter()
            .enumerate()
            .fold(0, |mask, (index, route)| {
                mask | u32::from(test(route.1[0])) << (index + 2)
            })
    };
    if bus.afio().debug_drive(port, bit).is_some() {
        return mark(&|name| name.starts_with("SYS_"));
    }
    // These functions take the pin whatever its mode is.
    let owners = mark(&|name| match name {
        "RCC_OSC_IN" | "RCC_OSC_OUT" => bus.rcc().read(CR) & CR_HSEON != 0,
        "RCC_OSC32_IN" | "RCC_OSC32_OUT" => bus.rcc().read(BDCR) & BDCR_LSEON != 0,
        "USB_DM" | "USB_DP" => clocked(bus, name),
        _ => false,
    });
    if owners != 0 {
        return owners;
    }
    let map = bus.afio().read(MAPR);
    let routed = |inputs_only: bool| {
        routes(pin)
            .iter()
            .enumerate()
            .fold(0, |mask, (index, route)| {
                let active = map & route.2 == route.3
                    && clocked(bus, route.1[0])
                    && (!inputs_only || route.1.iter().any(|signal| works_as_input(bus, signal)));
                mask | u32::from(active) << (index + 2)
            })
    };
    match bus.gpio(port).pin_mode(bit) {
        PinMode::Analog => 2,
        PinMode::OutputAf { .. } => routed(false),
        PinMode::OutputGp { .. } => 1,
        PinMode::InputFloating | PinMode::InputPull { .. } | PinMode::Reserved => 1 | routed(true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_follows_the_pin_mode_the_remap_and_the_clocks() {
        use crate::gpio::reg::CRH;
        let mut bus = Stm32f103Bus::new(None);
        let names = |bus: &Stm32f103Bus, pin| {
            let mask = selected(bus, PortId::A, pin);
            functions(pin)
                .iter()
                .enumerate()
                .filter(|(index, _)| mask >> index & 1 != 0)
                .map(|(_, function)| function.signals.join("/"))
                .collect::<Vec<_>>()
        };
        assert_eq!(names(&bus, 9), ["GPIO"]);
        assert_eq!(names(&bus, 13), ["SYS_JTMS-SWDIO"]);
        // USART1 clock on; PA9 as AF output and PA10 as floating input.
        bus.rcc_mut().write(APB2ENR, 1 << 14, u32::MAX);
        bus.gpio_mut(PortId::A).write(CRH, 0x4444_44b4, u32::MAX);
        assert_eq!(names(&bus, 9), ["USART1_TX"]);
        assert_eq!(names(&bus, 10), ["GPIO", "USART1_RX"]);
        bus.gpio_mut(PortId::A).write(CRH, 0x4444_4404, u32::MAX);
        assert_eq!(names(&bus, 9), ["Analog"]);

        // PA0 is the default pin of a TIM2 channel 1 input capture.
        bus.rcc_mut().write(APB1ENR, 1, u32::MAX);
        assert_eq!(names(&bus, 0), ["GPIO"]);
        let timer = &mut bus.tim[TimId::Two.index()];
        timer.write(tim::reg::CCMR1, 1, u32::MAX, mimop::time::Tick(0));
        assert_eq!(names(&bus, 0), ["GPIO", "TIM2_CH1/TIM2_ETR"]);
        let timer = &mut bus.tim[TimId::Two.index()];
        timer.write(tim::reg::CCMR1, 0, u32::MAX, mimop::time::Tick(0));
        assert_eq!(names(&bus, 0), ["GPIO"]);
        let timer = &mut bus.tim[TimId::Two.index()];
        timer.write(tim::reg::SMCR, 1 << 14, u32::MAX, mimop::time::Tick(0));
        assert_eq!(names(&bus, 0), ["GPIO", "TIM2_CH1/TIM2_ETR"]);

        // Encoder mode 1 counts on TI1 and TI2 without CCxS.
        let timer = &mut bus.tim[TimId::Two.index()];
        timer.write(tim::reg::SMCR, 1, u32::MAX, mimop::time::Tick(0));
        assert_eq!(names(&bus, 0), ["GPIO", "TIM2_CH1/TIM2_ETR"]);
        assert_eq!(names(&bus, 1), ["GPIO", "TIM2_CH2"]);
        assert_eq!(names(&bus, 2), ["GPIO"]);

        bus.rcc_mut().write(APB1ENR, 1 << 23, u32::MAX);
        assert_eq!(names(&bus, 11), ["USB_DM"]);

        // The break input of TIM1 on PB12 is in use once BDTR.BKE is set.
        bus.rcc_mut().write(APB2ENR, 1 << 11, u32::MAX);
        let break_input = |bus: &Stm32f103Bus| selected(bus, PortId::B, 28) & !1 != 0;
        assert!(!break_input(&bus));
        let timer = &mut bus.tim[TimId::One.index()];
        timer.write(tim::reg::BDTR, 1 << 12, u32::MAX, mimop::time::Tick(0));
        assert!(break_input(&bus));
    }

    #[test]
    fn routes_are_sorted_and_match_the_modelled_wiring() {
        assert!(ROUTES.is_sorted_by_key(|route| route.0));
        for (tim, defaults) in [
            ("TIM1", TIM1),
            ("TIM2", 0x300),
            ("TIM3", TIM3),
            ("TIM4", TIM4),
        ] {
            let id = crate::tim::TimId::ALL[usize::from(tim.as_bytes()[3] - b'1')];
            for map in (0..0x2000u32)
                .step_by(1 << 6)
                .filter(|map| map & !defaults == 0)
            {
                let mut afio = crate::afio::Afio::new();
                if afio.write(MAPR, map, u32::MAX).is_some() {
                    continue;
                }
                for (channel, (port, pin)) in
                    crate::af::timer_pins(id, &afio).into_iter().enumerate()
                {
                    if port.capabilities().pads & (1 << pin) == 0 {
                        continue;
                    }
                    let pin = port.index() as u8 * 16 + pin as u8;
                    let name = format!("{tim}_CH{}", channel + 1);
                    let active: Vec<_> = ROUTES
                        .iter()
                        .filter(|r| r.1.contains(&name.as_str()) && map & r.2 == r.3)
                        .map(|route| route.0)
                        .collect();
                    assert_eq!(active, [pin], "{name} with MAPR={map:#x}");
                }
            }
        }
    }
}
