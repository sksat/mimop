use essiun_stm32g071::{gpio::PortId, system::Stm32g071System as System};
mod common;
#[path = "../../../peripheral-ip/st/tests/common/timer_dma.rs"]
mod contract;

const RCC: u32 = 0x4002_1000;
const RCC_IOPENR: u32 = RCC + 0x34;
const GPIOA_MODER: u32 = 0x5000_0000;
const GPIOA_AFRL: u32 = GPIOA_MODER + 0x20;
const DMA: u32 = 0x4002_0000;
const DMAMUX: u32 = 0x4002_0800;
const TIM2: u32 = 0x4000_0000;
const TIM2_CCR1: u32 = TIM2 + 0x34;
const UP: u32 = DMA + 8;
const CC1: u32 = DMA + 28;
const CC: u32 = CC1;
const STATUS: u32 = DMA;
const TC: u32 = 1 << 1;
const IRQ: u32 = 9;
const MEM: u32 = 0x2000_0000;

fn setup(capture: bool, par: u32) -> System {
    let mut s = common::program(&[0xe7fe]);
    let c = if capture { CC1 } else { UP };
    let flags = 0xa83 | if capture { 0 } else { 16 };
    // PA0 in AF2 (TIM2_CH1) feeds the capture contract.
    for (a, v) in [
        (RCC_IOPENR, 1),
        (GPIOA_MODER, 0xebff_fffe),
        (GPIOA_AFRL, 2),
        (RCC + 0x38, 1),
        (RCC + 0x3c, 1),
        (TIM2 + 0x2c, 3),
        (
            DMAMUX + if capture { 4 } else { 0 },
            if capture { 26 } else { 31 },
        ),
        (MEM, 3),
        (MEM + 4, 1),
        (MEM + 8, 2),
        (c + 4, 3),
        (c + 8, par),
        (c + 12, MEM),
        (c, flags),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s
}

#[test]
fn dmamux_timer_ids_match_rm0444_table_59() {
    use essiun_stm32g071::dma_map::*;
    assert_eq!(TIM1_CH1, 20);
    assert_eq!(TIM1_UP, 25);
    assert_eq!(TIM2_CH1, 26);
    assert_eq!(TIM2_UP, 31);
    assert_eq!(TIM3_UP, 37);
    assert_eq!(TIM6_UP, 38);
    assert_eq!(TIM7_UP, 39);
    assert_eq!(TIM15_UP, 43);
    assert_eq!(TIM16_UP, 46);
    assert_eq!(TIM17_UP, 49);
}

#[test]
fn timer_dma_reaches_ccr_table() {
    let mut s = setup(false, TIM2_CCR1);
    s.cpu_write32(DMAMUX, u32::from(essiun_stm32g071::dma_map::TIM2_UP))
        .unwrap();
    s.cpu_write32(TIM2 + 0x0c, 1 << 8).unwrap();
    s.cpu_write32(TIM2, 1).unwrap();
    s.run_until(essiun_core::time::Tick(4));
    assert_eq!(s.cpu_read32(TIM2_CCR1), Ok(3));
}

#[test]
fn timer_dma_request_without_accepting_channel_expires() {
    let mut s = setup(false, TIM2_CCR1);
    s.cpu_write32(DMAMUX, 31).unwrap();
    s.cpu_write32(TIM2 + 0x0c, 1 << 8).unwrap();
    s.cpu_write32(TIM2, 1).unwrap();
    s.run_until(essiun_core::time::Tick(4));
    assert!(s.halt_reason().is_none(), "{:?}", s.halt_reason());
}
