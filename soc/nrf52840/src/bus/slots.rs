#[derive(Clone, Copy)]
enum Mode {
    Uart,
    Uarte,
    Spi,
    Spim,
    Spis,
    Twi,
    Twim,
    Twis,
}
impl Mode {
    fn name(self) -> &'static str {
        match self {
            Self::Uart => "UART",
            Self::Uarte => "UARTE",
            Self::Spi => "SPI",
            Self::Spim => "SPIM",
            Self::Spis => "SPIS",
            Self::Twi => "TWI",
            Self::Twim => "TWIM",
            Self::Twis => "TWIS",
        }
    }
}
pub(super) fn selected(a: u32, v: u32) -> Option<&'static str> {
    if a & 4095 != 0x500 {
        return None;
    }
    let mode = match (a >> 12, v) {
        (0x40002, 4) => Mode::Uart,
        (0x40002 | 0x40028, 8) => Mode::Uarte,
        (0x40003 | 0x40004 | 0x40023, 1) => Mode::Spi,
        (0x40003 | 0x40004 | 0x40023, 2) => Mode::Spis,
        (0x40003 | 0x40004 | 0x40023 | 0x4002f, 7) => Mode::Spim,
        (0x40003 | 0x40004, 5) => Mode::Twi,
        (0x40003 | 0x40004, 6) => Mode::Twim,
        (0x40003 | 0x40004, 9) => Mode::Twis,
        _ => return None,
    };
    Some(mode.name())
}
pub(crate) fn name(a: u32) -> &'static str {
    match a >> 12 {
        0..=0xff => "NVMC flash",
        0x40000 => "CLOCK/POWER",
        0x40001 => "RADIO",
        0x40002 => "UARTE0/UART0",
        0x40003 => "SPIM0/TWIM0/SPIS0/TWIS0",
        0x40004 => "SPIM1/TWIM1/SPIS1/TWIS1",
        0x40005 => "NFCT",
        0x40006 => "GPIOTE",
        0x40007 => "SAADC",
        0x40008 => "TIMER0",
        0x40009 => "TIMER1",
        0x4000a => "TIMER2",
        0x4000b => "RTC0",
        0x4000c => "TEMP",
        0x4000d => "RNG",
        0x4000e => "ECB",
        0x4000f => "CCM/AAR",
        0x40010 => "WDT",
        0x40011 => "RTC1",
        0x40012 => "QDEC",
        0x40013 => "COMP/LPCOMP",
        0x40014..=0x40019 => "EGU/SWI",
        0x4001a => "TIMER3",
        0x4001b => "TIMER4",
        0x4001c => "PWM0",
        0x4001d => "PDM",
        0x4001e => "NVMC",
        0x4001f => "PPI",
        0x40020 => "MWU",
        0x40021 => "PWM1",
        0x40022 => "PWM2",
        0x40023 => "SPIM2/SPIS2",
        0x40024 => "RTC2",
        0x40025 => "I2S",
        0x40027 => "USBD",
        0x40028 => "UARTE1",
        0x40029 => "QSPI",
        0x4002d => "PWM3",
        0x4002f => "SPIM3",
        0x50000 => "GPIO",
        0x10000 => "FICR",
        0x10001 => "UICR",
        _ => "unknown nRF52840 address",
    }
}
