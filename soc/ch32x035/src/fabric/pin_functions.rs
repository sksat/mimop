//! Functions that a pad can carry (RM §8.3.2.1, datasheet Table 2-3) and the
//! ones that firmware selected. Pads count 24 per port from port A.
use super::*;
use mimop::board_io::PinFunction;

/// NSS, SCK, MISO and MOSI for each SPI1_RM value.
pub(super) const SPI_PADS: [[usize; 4]; 4] = [
    [4, 5, 6, 7],
    [45, 39, 8, 9],
    [12, 11, 9, 10],
    [52, 53, 54, 55],
];
/// SCL and SDA for each I2C1_RM value.
const I2C_PADS: [[usize; 2]; 8] = [
    [10, 11],
    [13, 14],
    [64, 65],
    [67, 66],
    [65, 64],
    [66, 67],
    [65, 64],
    [66, 67],
];

/// The peripheral that must be clocked for a signal to reach its pad.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Owner {
    Spi,
    I2c,
    Usart(usize),
    Timer(usize),
}
type Route = (&'static str, Owner, usize);

/// Every remappable signal with its pad under `pcfr`; pad 72 means none.
fn routes(pcfr: u32) -> [Route; 46] {
    const USART: [[&str; 5]; 4] = [
        [
            "USART1_TX",
            "USART1_RX",
            "USART1_CTS",
            "USART1_RTS",
            "USART1_CK",
        ],
        [
            "USART2_TX",
            "USART2_RX",
            "USART2_CTS",
            "USART2_RTS",
            "USART2_CK",
        ],
        [
            "USART3_TX",
            "USART3_RX",
            "USART3_CTS",
            "USART3_RTS",
            "USART3_CK",
        ],
        [
            "USART4_TX",
            "USART4_RX",
            "USART4_CTS",
            "USART4_RTS",
            "USART4_CK",
        ],
    ];
    const TIMER: [[&str; 9]; 2] = [
        [
            "TIM1_CH1",
            "TIM1_CH2",
            "TIM1_CH3",
            "TIM1_CH4",
            "TIM1_ETR",
            "TIM1_BKIN",
            "TIM1_CH1N",
            "TIM1_CH2N",
            "TIM1_CH3N",
        ],
        [
            "TIM2_CH1",
            "TIM2_CH2",
            "TIM2_CH3",
            "TIM2_CH4",
            "TIM2_ETR",
            "TIM2_BKIN",
            "TIM2_CH1N",
            "TIM2_CH2N",
            "TIM2_CH3N",
        ],
    ];
    let spi = SPI_PADS[(pcfr & 3) as usize];
    let i2c = I2C_PADS[(pcfr >> 2 & 7) as usize];
    let tim3 = Fabric::timer_routes(pcfr, 2);
    let mut all = [("", Owner::Spi, 72); 46];
    let mut slots = all.iter_mut();
    let mut add = |name, owner, pad| *slots.next().unwrap() = (name, owner, pad);
    for (i, names) in USART.iter().enumerate() {
        let (tx_bank, tx, rx_bank, rx) = Fabric::pins(pcfr, i);
        let (cts, rts) = Fabric::flow_pads(pcfr, i);
        let pads = [
            tx_bank * 24 + tx,
            rx_bank * 24 + rx,
            cts,
            rts,
            Fabric::ck_pad(pcfr, i),
        ];
        for (name, pad) in names.iter().zip(pads) {
            add(name, Owner::Usart(i), pad);
        }
    }
    for (name, pad) in ["SPI1_NSS", "SPI1_SCK", "SPI1_MISO", "SPI1_MOSI"]
        .into_iter()
        .zip(spi)
    {
        add(name, Owner::Spi, pad);
    }
    for (name, pad) in ["I2C1_SCL", "I2C1_SDA"].into_iter().zip(i2c) {
        add(name, Owner::I2c, pad);
    }
    for (i, names) in TIMER.iter().enumerate() {
        let pads = Fabric::timer_routes(pcfr, i)
            .into_iter()
            .chain([Fabric::etr_route(pcfr, i)])
            .chain(Fabric::aux_routes(pcfr, i));
        for (name, pad) in names.iter().zip(pads) {
            add(name, Owner::Timer(i), pad);
        }
    }
    add("TIM3_CH1", Owner::Timer(2), tim3[0]);
    add("TIM3_CH2", Owner::Timer(2), tim3[1]);
    all
}

/// `value` in every remap field, truncated to the width of the field.
fn every_field(value: u32) -> u32 {
    [
        (0, 2),
        (2, 3),
        (5, 2),
        (7, 3),
        (10, 2),
        (12, 3),
        (15, 3),
        (18, 3),
        (21, 2),
    ]
    .into_iter()
    .fold(0, |pcfr, (shift, width)| {
        pcfr | (value & ((1 << width) - 1)) << shift
    })
}

/// Remappable signals of a pad, each once.
fn remappable(pad: usize) -> Vec<&'static str> {
    let mut names = Vec::new();
    for value in 0..8 {
        for (name, _, at) in routes(every_field(value)) {
            if at == pad && !names.contains(&name) {
                names.push(name);
            }
        }
    }
    names
}

/// Signals that use the pad in analog mode.
#[rustfmt::skip]
fn analog(pad: usize) -> &'static [&'static str] {
    match pad {
        0 => &["ADC_IN0", "CMP1_P1"],
        1 => &["ADC_IN1", "OPA1_N2", "OPA2_N2"],
        2 => &["ADC_IN2", "CMP3_N0", "OPA2_OUT1"],
        3 => &["ADC_IN3", "OPA1_OUT0"],
        4 => &["ADC_IN4", "OPA2_OUT0"],
        5 => &["ADC_IN5", "OPA2_N0"],
        6 => &["ADC_IN6", "OPA1_N0"],
        7 => &["ADC_IN7", "OPA2_P0"],
        11 => &["CMP2_P1"],
        12 => &["CMP2_P0"],
        13 => &["CMP3_P0"],
        14 => &["CMP3_P1"],
        22 => &["CMP2_N0"],
        23 => &["CMP1_N1"],
        24 => &["ADC_IN8", "OPA1_P0"],
        25 => &["ADC_IN9", "OPA2_N1"],
        27 => &["OPA2_P1"],
        28 => &["OPA1_P2"],
        29 => &["OPA1_OUT1"],
        30 => &["OPA1_N1"],
        31 => &["OPA2_P2"],
        32 => &["OPA1_P1"],
        48 => &["ADC_IN10"],
        49 => &["ADC_IN11"],
        50 => &["ADC_IN12"],
        51 => &["ADC_IN13", "CMP1_N0", "CMP2_N1", "CMP3_N1"],
        67 => &["CMP1_P0"],
        _ => &["Analog"],
    }
}

/// Signals with a single pad. PIOC, the comparators and USB PD are listed
/// because the chip offers them; mimop does not emulate them.
fn fixed(pad: usize) -> &'static [&'static str] {
    match pad {
        1 => &["CMP1_OUT"],
        26 => &["CMP2_OUT"],
        27 => &["CMP3_OUT"],
        33 => &["MCO"],
        55 => &["PIOC_IO0"],
        62 => &["CC1"],
        63 => &["CC2"],
        64 => &["USB_DM"],
        65 => &["USB_DP"],
        66 => &["DIO", "PIOC_IO0"],
        67 => &["DCK", "PIOC_IO1"],
        _ => &[],
    }
}

/// GPIO, the analog mode and the other functions of a pad.
pub(crate) fn functions(pad: usize) -> Vec<PinFunction> {
    [
        PinFunction::new(["GPIO"]),
        PinFunction::new(analog(pad).iter().copied()),
    ]
    .into_iter()
    .chain(
        fixed(pad)
            .iter()
            .copied()
            .chain(remappable(pad))
            .map(|name| PinFunction::new([name])),
    )
    .collect()
}

impl Fabric {
    /// Entries of [`functions`] that firmware selected. The pin mode, the
    /// remapping and the peripheral clocks decide, as on the STM32F1.
    pub(crate) fn selected_functions(&self, pad: usize) -> u32 {
        const GPIO: u32 = 1;
        const ANALOG: u32 = 2;
        let fixed = fixed(pad);
        let mark = |name: &str| {
            fixed
                .iter()
                .position(|&n| n == name)
                .map_or(0, |index| 4 << index)
        };
        let (gpio, pin) = (&self.gpio[pad / 24], pad % 24);
        let output = gpio.af_output(pin);
        let input = gpio.input(pin);
        // The USB clock runs after reset, so the pull-up of the device tells.
        let usb = mark("USB_DM") | mark("USB_DP");
        if usb != 0 && self.ahb & usbfs::GATE != 0 && self.usb.device.attached() {
            return usb;
        }
        if !output && !input {
            return if gpio.mode(pin) == 0 { ANALOG } else { GPIO };
        }
        let names = remappable(pad);
        let routed = routes(self.pcfr)
            .into_iter()
            .filter(|&(name, owner, at)| {
                at == pad && self.owner_clocked(owner) && (output || self.reads_input(name, owner))
            })
            .filter_map(|(name, ..)| names.iter().position(|&n| n == name))
            .fold(0, |mask, index| mask | 4 << (fixed.len() + index));
        // SWD keeps PC18 and PC19 until firmware gives them another mode.
        let debug = mark("DIO") | mark("DCK");
        match (input, debug) {
            (false, _) => routed,
            (true, 0) => GPIO | routed,
            (true, debug) => debug | routed,
        }
    }

    fn owner_clocked(&self, owner: Owner) -> bool {
        match owner {
            Owner::Spi => self.apb2 & !self.rst2 & SPI != 0,
            Owner::I2c => self.apb1 & !self.rst1 & I2C != 0,
            Owner::Usart(i) => self.clocked(i),
            Owner::Timer(i) => self.running(i),
        }
    }

    /// Whether a pad in input mode carries `name`.
    fn reads_input(&self, name: &str, owner: Owner) -> bool {
        let role = name.split_once('_').map_or("", |(_, role)| role);
        match owner {
            Owner::Spi => role == "MISO",
            Owner::I2c => false,
            Owner::Usart(i) => role == "RX" || role == "CTS" && self.serial[i].cts_enabled(),
            Owner::Timer(i) => match role {
                "BKIN" => self.tim[i].braking(),
                "ETR" => self.tim[i].uses_etr(),
                "CH1" | "CH2" | "CH3" | "CH4" => {
                    self.tim[i].captures(usize::from(role.as_bytes()[2] - b'1'))
                }
                _ => false,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Datasheet Table 2-3 without the analog and fixed functions. The suffix
    /// is the value of the remap field.
    const TABLE: &[(usize, &str)] = &[
        (0, "T2C1 T2C1_2 CTS2"),
        (1, "T2C2 T2C2_2 RTS2 CTS2_1"),
        (2, "T2C3 T2C3_1 T2ET_5 T2ET_6 TX2 RTS2_1"),
        (3, "T2C4 T2C4_1 T3C1_3 RX2 CTS3_2"),
        (4, "T3C2_3 CK2 RTS3_2 CS"),
        (5, "TX4_1 CTS4_4 SCK"),
        (6, "T1BK_1 T3C1 CK4_1 RTS4_4 MISO"),
        (7, "T1C1N_1 T3C2 CTS4_1 TX1_3 MOSI"),
        (8, "RTS4 RTS1_2 CK4_4 RTS4_2 RTS4_5 MISO_1"),
        (9, "T2BK_1 T2BK_3 RX4_1 CTS1_2 MOSI_1 MISO_2"),
        (10, "TX1_1 RX4_3 SCL MOSI_2"),
        (11, "RX1_1 SDA SCK_2"),
        (12, "T2C2_5 T2C1N_1 T2C1N_3 CS_2"),
        (13, "T2C3_5 T2C2N_1 T2C2N_3 RTS4_3 CTS1_3 SCL_1"),
        (14, "T2C3N_1 T2C3N_3 CTS4_3 RTS1_3 SDA_1"),
        (15, "TX2_2 TX2_4"),
        (16, "RX2_2 RX2_4"),
        (17, "CTS2_2 CTS2_4"),
        (18, "T2ET_1 T2ET_3 TX3_2"),
        (19, "T2ET T2ET_2 RX2_1"),
        (20, "T2BK T2BK_2 TX2_1"),
        (21, "T2C1N RTS2_2"),
        (22, "T2C2N T2C2N_2 CK2_2 CK2_4"),
        (23, "T2C3N T2C3N_2 CK2_1"),
        (24, "T1C2N_1 TX4"),
        (25, "T1C3N_1 RX4"),
        (26, "RX1_3 CK4 CK4_2 CK4_5"),
        (27, "T2C3_2 T2C3_3 T2C3N_5 T2C3N_6 TX3"),
        (28, "T2C4_2 T2C4_3 T2BK_5 T2BK_6 T3C1_1 RX3"),
        (29, "T1BK T1BK_2 T3C2_1 CK3 CK1_2 CK3_1"),
        (30, "T1C1N T1C1N_2 CTS3 CTS3_1"),
        (31, "T1C2N T1C2N_2 RTS3 RTS3_1"),
        (32, "T1C3N T1C3N_2 CK3_2 CK4_3"),
        (33, "T1C1 T1C1_1 T1C1_2 CK1 CK1_1 TX4_3"),
        (34, "T1C2 T1C2_1 T1C2_2 TX1 TX1_2"),
        (35, "T1C3 T1C3_1 T1C3_2 T2C1N_6 RX1 RX1_2"),
        (36, "T1C4_2 T2C2N_5 T2C2N_6 CK1_3"),
        (37, "TX4_4"),
        (38, "RX3_2"),
        (39, "T2C2_1 T2C2_3 CTS4 CTS4_2 CTS4_5 SCK_1"),
        (40, "T2C1_4 TX3_3"),
        (41, "T2C2_4 RX3_3"),
        (42, "T2C3_4 CTS3_3"),
        (43, "T2C4_4 RTS3_3"),
        (44, "CK2_3"),
        (45, "T2C1_1 T2C1_3 RTS4_1 CS_1"),
        (48, "T1C1_3 T2C4_5 T2C4_6 T2BK_4 TX2_3"),
        (49, "T1C2_3 T2C1N_4 RX2_3"),
        (50, "T1C3_3 T2C2N_4 CTS2_3"),
        (51, "T1C4_3 T2C3N_4 T2C1N_2 RTS2_3 RTS2_4"),
        (52, "T1BK_3 T2ET_4 CS_3"),
        (53, "T1C1N_3 SCK_3"),
        (54, "T1C2N_3 MISO_3"),
        (55, "T1C3N_3 MOSI_3"),
        (62, "T1C3_4 T2C2_6"),
        (63, "T1ET_4 T2C3_6"),
        (64, "T1C4 T1C4_1 CTS1 CTS1_1 TX4_2 RX4_5 SCL_2 SDA_4"),
        (65, "T1ET T1ET_1 RTS1 RTS1_1 RX4_2 TX4_5 SDA_2 SCL_4"),
        (66, "T1ET_2 T1ET_3 T2C1N_5 T3C2_2 TX3_1 SDA_3 SCL_5"),
        (67, "T2C1_5 T2C1_6 T3C1_2 RX3_1 RX4_4 SCL_3 SDA_5"),
    ];

    fn signal(short: &str) -> String {
        for (role, name) in [
            ("TX", "TX"),
            ("RX", "RX"),
            ("CTS", "CTS"),
            ("RTS", "RTS"),
            ("CK", "CK"),
        ] {
            if let Some(number) = short.strip_prefix(role) {
                return format!("USART{number}_{name}");
            }
        }
        match short {
            "CS" => return "SPI1_NSS".into(),
            "SCK" | "MISO" | "MOSI" => return format!("SPI1_{short}"),
            "SCL" | "SDA" => return format!("I2C1_{short}"),
            _ => {}
        }
        let (timer, role) = short[1..].split_at(1);
        let role = match role {
            "ET" => "ETR".into(),
            "BK" => "BKIN".into(),
            channel => channel.replace('C', "CH"),
        };
        format!("TIM{timer}_{role}")
    }

    #[test]
    fn routes_match_the_datasheet() {
        use std::collections::BTreeSet;
        let mut expected = BTreeSet::new();
        for &(pad, functions) in TABLE {
            for function in functions.split(' ') {
                let (short, value) = function.split_once('_').unwrap_or((function, "0"));
                expected.insert((signal(short), value.parse::<u32>().unwrap(), pad));
            }
        }
        // Values with don't-care bits as Table 2-3 writes them, RM §8.3.2.1.
        let canonical = |name: &str, value: u32| match name.split('_').next().unwrap() {
            "TIM1" | "USART2" => value.min(4),
            "TIM2" => value.min(6),
            "USART4" | "I2C1" if value > 5 => value - 2,
            _ => value,
        };
        let mut actual = BTreeSet::new();
        for value in 0..8 {
            for (name, _, pad) in routes(every_field(value)) {
                let width = match name.split('_').next().unwrap() {
                    "SPI1" | "TIM3" | "USART1" | "USART3" => 2,
                    _ => 3,
                };
                if value < 1 << width && pad < 72 {
                    actual.insert((name.to_owned(), canonical(name, value), pad));
                }
            }
        }
        let missing: Vec<_> = expected.difference(&actual).collect();
        let extra: Vec<_> = actual.difference(&expected).collect();
        assert!(
            missing.is_empty() && extra.is_empty(),
            "missing {missing:?}\nextra {extra:?}"
        );
        assert!((0..72).all(|pad| functions(pad).len() <= 32));
    }

    #[test]
    fn selection_follows_the_pin_mode_the_remap_and_the_clocks() {
        const RCC_APB2: u32 = 0x40021018;
        const RCC_APB1: u32 = 0x4002101c;
        const PORT_B: u32 = 0x40010c00;
        const PORT_C: u32 = 0x40011000;
        let names = |bus: &Fabric, pad| {
            let mask = bus.selected_functions(pad);
            functions(pad)
                .iter()
                .enumerate()
                .filter(|(index, _)| mask >> index & 1 != 0)
                .map(|(_, function)| function.signals.join("/"))
                .collect::<Vec<_>>()
        };
        let mut bus = Fabric::default();
        assert_eq!(names(&bus, 34), ["GPIO"]);
        assert_eq!(names(&bus, 66), ["DIO"]);
        // PB10 as USART1_TX and PB11 as its floating input.
        bus.access(RCC_APB2, 4, Some(rcc_afio::USART1EN | AFIOEN | 7 << 2))
            .unwrap();
        bus.access(PORT_B + 4, 4, Some(0x4444_4b44)).unwrap();
        assert_eq!(names(&bus, 34), ["USART1_TX"]);
        assert_eq!(names(&bus, 35), ["GPIO", "USART1_RX"]);
        bus.access(PORT_B + 4, 4, Some(0x4444_4044)).unwrap();
        assert_eq!(names(&bus, 34), ["Analog"]);
        // TIM1 in external clock mode 2 reads PC17.
        bus.access(RCC_APB2, 4, Some(TIM1EN | AFIOEN | 7 << 2))
            .unwrap();
        assert_eq!(names(&bus, 65), ["GPIO"]);
        bus.access(0x40012c08, 2, Some(1 << 14)).unwrap();
        assert_eq!(names(&bus, 65), ["GPIO", "TIM1_ETR"]);
        // I2C1 remapped to PC19 and PC18.
        bus.access(RCC_APB1, 4, Some(I2C)).unwrap();
        bus.access(PCFR1, 4, Some(3 << 2)).unwrap();
        bus.access(PORT_C + 28, 4, Some(0x4444_bb44)).unwrap();
        assert_eq!(names(&bus, 66), ["I2C1_SDA"]);
        assert_eq!(names(&bus, 67), ["I2C1_SCL"]);
    }
}
