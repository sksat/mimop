use mimop_stm32g071::{gpio::PortId, system::Stm32g071System as System};

#[path = "../../../soc/stm32-common/tests/common/adc_trigger.rs"]
mod contract;
use contract::write;
const ADC: u32 = 0x40012400;
const DR: u32 = ADC + 64;
const EOC: u32 = 4;
const DMA_DELAY: u64 = 0;
const LATENCY: u64 = 14;
const UPDATE: u32 = 3;
const PWM: u32 = 1;
const EXTI: u32 = 7;
const TIM3: u32 = 0x40000400;
const CC_TIMER: u32 = 0x40012c00;
const CC: usize = 4;
const INPUT: u8 = 0;
const COUNT: u32 = 0x4002000c;
const EDGES: &[u32] = &[1, 2, 3];
const POWER: &[(u32, u32)] = &[
    (0x40021040, 1 << 20 | 1 << 11),
    (0x4002103c, 2),
    (0x40021038, 1),
    (0x40021034, 1),
    (0x50000000, 0),
    (ADC + 8, 1 << 28),
];
const ENABLE: &[(u32, u32)] = &[(ADC + 40, 1), (ADC + 8, 1 << 28 | 1)];
const DMA: &[(u32, u32)] = &[
    (0x40020800, 5),
    (COUNT, 2),
    (COUNT + 4, DR),
    (COUNT + 8, 0x20000000),
    (COUNT - 4, 0x5a1),
];
fn machine() -> System {
    System::new(None)
}
fn arm(s: &mut System, sel: u32, edge: u32, dma: bool) {
    write(s, ADC + 12, sel << 6 | edge << 10 | if dma { 3 } else { 0 });
    write(s, ADC + 8, 1 << 28 | 5);
}
fn high(s: &mut System) {
    s.bus_mut().set_external(PortId::A, 11, Some(true));
}

// RM0444 §§15, 21.4.2. Only MMS2 feeds EXTSEL=0, independently of MMS.
#[test]
fn trgo2_channel_and_pulse_modes_reach_adc() {
    for (mms2, latency) in [(2, 128), (8, 32), (9, 64), (11, 64), (14, 32), (15, 32)] {
        let mut s = contract::setup(0, 1, false);
        for (off, v) in [
            (4, mms2 << 20),
            (44, 127),
            (0x58, 32),
            (0x5c, 64),
            (0x54, 0x7070),
            (0, 1),
        ] {
            write(&mut s, CC_TIMER + off, v);
        }
        contract::check_sample(&mut s, latency + LATENCY);
    }
}
