use essiun_stm32f103::{gpio::PortId, system::Stm32f103System as System};

#[path = "../../../peripheral-ip/st/tests/common/adc_trigger.rs"]
mod contract;
use contract::write;
const ADC: u32 = 0x40012400;
const DR: u32 = ADC + 76;
const EOC: u32 = 2;
const DMA_DELAY: u64 = 0;
const LATENCY: u64 = 28;
const UPDATE: u32 = 4;
const PWM: u32 = 3;
const EXTI: u32 = 6;
const TIM3: u32 = 0x40000400;
const CC_TIMER: u32 = 0x40000000;
const CC: usize = 2;
const INPUT: u8 = 0;
const COUNT: u32 = 0x4002000c;
const EDGES: &[u32] = &[1];
const POWER: &[(u32, u32)] = &[
    (0x40021018, 0x60d),
    (0x4002101c, 3),
    (0x40021014, 1),
    (0x40010800, 0),
    (0x40010404, 2048),
    (0x40010408, 2048),
];
const ENABLE: &[(u32, u32)] = &[];
const DMA: &[(u32, u32)] = &[
    (COUNT, 2),
    (COUNT + 4, DR),
    (COUNT + 8, 0x20000000),
    (COUNT - 4, 0x5a1),
];
fn machine() -> System {
    System::new(None)
}
fn arm(s: &mut System, sel: u32, edge: u32, dma: bool) {
    write(
        s,
        ADC + 8,
        1 | sel << 17 | edge << 20 | if dma { 256 } else { 0 },
    );
}
fn high(s: &mut System) {
    s.bus_mut().gpio_mut(PortId::A).set_external(11, Some(true));
}
