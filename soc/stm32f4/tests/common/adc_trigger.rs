use super::{PortId, System};

#[path = "../../../../soc/stm32-common/tests/common/adc_trigger.rs"]
mod contract;
use contract::write;
const ADC: u32 = 0x40012000;
const DR: u32 = ADC + 76;
const EOC: u32 = 2;
const DMA_DELAY: u64 = 0;
const LATENCY: u64 = 30;
const UPDATE: u32 = 8;
const PWM: u32 = 3;
const EXTI: u32 = 15;
const TIM3: u32 = 0x40000400;
const CC_TIMER: u32 = 0x40000000;
const CC: usize = 2;
const INPUT: u8 = 0;
const COUNT: u32 = 0x40026414;
const EDGES: &[u32] = &[1, 2, 3];
const POWER: &[(u32, u32)] = &[
    (0x40023844, 256),
    (0x40023840, 3),
    (0x40023830, 1 << 22 | 1),
];
const ENABLE: &[(u32, u32)] = &[];
const DMA: &[(u32, u32)] = &[
    (COUNT, 2),
    (COUNT + 4, DR),
    (COUNT + 8, 0x20000000),
    (COUNT - 4, 0x2d01),
];
fn machine() -> System {
    System::new(None)
}
fn arm(s: &mut System, sel: u32, edge: u32, dma: bool) {
    write(
        s,
        ADC + 8,
        1 | sel << 24 | edge << 28 | if dma { 768 } else { 0 },
    );
}
fn high(s: &mut System) {
    s.bus_mut().gpio_mut(PortId::A).set_external(11, Some(true));
}

#[test]
fn adc_selectors_follow_timer_availability() {
    // RM0383 §11.12.3 and RM0390 §13. TIM1 is present on both parts, TIM8 only on F446.
    let tim1_cc4 = 1 << 20;
    for value in [
        tim1_cc4,
        12 << 16 | 1 << 20,
        13 << 16 | 1 << 20,
        14 << 16 | 1 << 20,
        13 << 24 | 1 << 28,
        14 << 24 | 1 << 28,
    ] {
        let mut s = machine();
        write(&mut s, 0x40023844, 256);
        write(&mut s, ADC + 8, value);
        if super::HAS_TIM8 || value == tim1_cc4 {
            assert_eq!(s.bus_mut().take_unsupported(), None);
            continue;
        }
        assert!(
            s.bus_mut()
                .take_unsupported()
                .unwrap()
                .contains("unsupported:")
        );
    }
}
