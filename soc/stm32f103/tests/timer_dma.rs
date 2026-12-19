use essiun_stm32f103::{gpio::PortId, system::Stm32f103System as System};
mod common;
#[path = "../../../peripheral-ip/st/tests/common/timer_dma.rs"]
mod contract;
const UP: u32 = 0x4002_001c;
const CC: u32 = 0x4002_0058;
const STATUS: u32 = 0x4002_0000;
const TC: u32 = 1 << 5;
const IRQ: u32 = 12;
const MEM: u32 = 0x2000_0000;
fn setup(capture: bool, par: u32) -> System {
    let mut s = common::program(&[0xe7fe]);
    let c = if capture { CC } else { UP };
    let flags = 0xa83 | if capture { 0 } else { 16 };
    for (a, v) in [
        (0x40021014, 1),
        (0x4002101c, 3),
        (0x40021018, 1 << 11),
        (0x4000002c, 3),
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
fn shared_request() {
    let mut s = setup(false, MEM + 16);
    s.cpu_write32(0x4000040c, 1 << 11).unwrap();
    s.cpu_write32(0x40000414, 8).unwrap();
    s.run_until(essiun_core::time::Tick(1));
    assert_eq!(s.cpu_read32(MEM + 16), Ok(3));
    s.cpu_write32(0x4000000c, 256).unwrap();
    s.cpu_write32(0x40000014, 1).unwrap();
    s.run_until(essiun_core::time::Tick(2));
    assert_eq!(s.cpu_read32(MEM + 16), Ok(1));
}
#[test]
fn unsupported_sources() {
    let mut s = setup(false, 0x40000034);
    s.cpu_write32(0x40012c0c, 1 << 13).unwrap();
    s.step_one();
    assert!(s.halt_reason().unwrap().contains("TIM DMA request"));
}

#[test]
fn memory_copy_cannot_target_timer_registers() {
    let mut s = common::program(&[0xe7fe]);
    for (a, v) in [
        (0x40021014, 1),
        (0x4002101c, 1),
        (UP + 4, 1),
        (UP + 8, MEM),
        (UP + 12, 0x40000034),
        (MEM, 7),
        (UP, 0x4001),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s.run_until(essiun_core::time::Tick(1));
    assert_eq!(s.cpu_read32(0x40000034), Ok(0));
    assert_ne!(s.cpu_read32(STATUS).unwrap() & (8 << 4), 0);
}

// RM0008 Table 78: TIM1_CH2 shares DMA1 channel 3 with TIM3_CH4/UP.
#[test]
fn tim1_ch2_requests_channel_3() {
    let mut s = common::program(&[0xe7fe]);
    let ch3 = 0x4002_0030;
    for (a, v) in [
        (0x40021014, 1),
        (0x40021018, 1 << 11),
        (MEM, 7),
        (ch3 + 4, 1),
        (ch3 + 8, MEM + 16),
        (ch3 + 12, MEM),
        (ch3, 0xa91),
        (0x40012c0c, 1 << 10),
        (0x40012c14, 1 << 2),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s.run_until(essiun_core::time::Tick(2));
    assert!(s.halt_reason().is_none(), "{:?}", s.halt_reason());
    assert_eq!(s.cpu_read32(MEM + 16), Ok(7));
}
