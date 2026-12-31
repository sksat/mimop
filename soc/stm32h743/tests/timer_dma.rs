use mimop_stm32h743::{gpio::PortId, system::Stm32h743System as System};
mod common;
#[path = "../../../soc/stm32-common/tests/common/timer_dma.rs"]
mod contract;
const UP: u32 = 0x4002_0010;
const CC: u32 = UP;
const STATUS: u32 = 0x4002_0000;
const TC: u32 = 1 << 5;
const IRQ: u32 = 11;
const MEM: u32 = 0x2400_0000;
fn setup(capture: bool, par: u32) -> System {
    let mut s = common::program(&[0xe7fe]);
    let c = if capture { CC } else { UP };
    let flags = 0x5411 | if capture { 0 } else { 64 };
    for (a, v) in [
        (0x580244d8, 1),
        (0x580244e0, 1),
        (0x580244e8, 0x1c1),
        (0x580244f0, 1),
        (0x58020000, 2),
        (0x58020020, 1),
        (0x40020800, if capture { 18 } else { 22 }),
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
fn unsupported_sources() {
    for (t, bit) in [(0x40001800, 256), (0x40001c00, 256), (0x40002000, 256)] {
        let mut s = setup(false, 0x40000034);
        s.cpu_write32(t + 12, bit).unwrap();
        s.step_one();
        assert!(s.halt_reason().unwrap().contains("TIM DMA request"));
    }
}

#[test]
fn basic_timer_pulses_both_controllers_once() {
    let mut s = common::program(&[0xe7fe]);
    let t = 0x40001000;
    for (a, v) in [
        (0x580244d8, 3),
        (0x580244e8, 16),
        (t + 12, 0x1f00),
        (MEM, 27),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    assert_eq!(s.cpu_read32(t + 12), Ok(256));
    for i in 0..2 {
        let c = UP + i * 1024;
        for (a, v) in [
            (0x40020800 + i * 32, 69),
            (c + 4, 2),
            (c + 8, MEM + 4 + i * 4),
            (c + 12, MEM),
            (c, 0x5541),
        ] {
            s.cpu_write32(a, v).unwrap();
        }
    }
    s.cpu_write32(t + 20, 1).unwrap();
    s.run_until(mimop::time::Tick(4));
    for i in 0..2 {
        assert_eq!(s.cpu_read32(UP + i * 1024 + 4), Ok(1));
        assert_eq!(s.cpu_read32(MEM + 4 + i * 4), Ok(27));
    }
}

#[test]
fn live_mux_change_to_trigger_and_commutation() {
    // RM0433 DMAMUX1 request mapping, TIM1_DIER and TIM1_EGR.
    for (request, event) in [(16, 64), (17, 32)] {
        let mut s = setup(false, 0x40000034);
        s.cpu_write32(0x40020800, request).unwrap();
        s.cpu_write32(0x4001000c, event << 8).unwrap();
        for n in 1..=2 {
            s.cpu_write32(0x40010014, event).unwrap();
            s.run_until(mimop::time::Tick(n));
            assert_eq!(s.cpu_read32(UP + 4), Ok(3 - n as u32));
        }
    }
}

#[test]
fn timer_request_preserves_tcm_access_limits() {
    let mut s = setup(false, 0x20000000);
    s.cpu_write32(0x4000000c, 256).unwrap();
    s.cpu_write32(0x40000014, 1).unwrap();
    s.run_until(mimop::time::Tick(1));
    assert_ne!(s.cpu_read32(STATUS).unwrap() & 8, 0);
}
