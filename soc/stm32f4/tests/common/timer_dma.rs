use super::PortId;
use super::System;
#[path = "../../../../soc/stm32-common/tests/common/timer_dma.rs"]
mod contract;

fn machine() -> System {
    let mut s = System::new(None);
    let b = s.bus_mut();
    b.load_flash(0, &0x2002_0000u32.to_le_bytes());
    b.load_flash(4, &0x0800_0101u32.to_le_bytes());
    b.load_flash(0x100, &0xe7feu16.to_le_bytes());
    s.reset().unwrap();
    s
}
const UP: u32 = 0x4002_6028;
const CC: u32 = 0x4002_6088;
const STATUS: u32 = 0x4002_6000;
const TC: u32 = 1 << 11;
const IRQ: u32 = 12;
const MEM: u32 = 0x2000_0000;
fn setup(capture: bool, par: u32) -> System {
    let mut s = machine();
    let c = if capture { CC } else { UP };
    let flags = 3 << 25 | 0x5411 | if capture { 0 } else { 64 };
    for (a, v) in [
        (0x40023830, (1 << 21) | 1),
        (0x40023840, 1),
        (0x40023844, 1 | (7 << 16)),
        (0x40020000, 2),
        (0x40020020, 1),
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
    s.cpu_write32(0x4000000c, 1 << 11).unwrap();
    s.cpu_write32(0x40000014, 8).unwrap();
    s.run_until(mimop::time::Tick(1));
    assert_eq!(s.cpu_read32(MEM + 16), Ok(3));
    s.cpu_write32(0x4000000c, 256).unwrap();
    s.cpu_write32(0x40000014, 1).unwrap();
    s.run_until(mimop::time::Tick(2));
    assert_eq!(s.cpu_read32(MEM + 16), Ok(1));
}
#[test]
fn unsupported_sources() {
    for (t, bit) in [(0x40014000, 256), (0x40014400, 256), (0x40014800, 256)] {
        let mut s = setup(false, 0x40000034);
        s.cpu_write32(t + 12, bit).unwrap();
        s.step_one();
        assert!(s.halt_reason().unwrap().contains("TIM DMA request"));
    }
}

#[test]
fn packed_double_buffer_on_timer_update() {
    // RM0383 and RM0390 §9.3, Tables 27/28 respectively. TIM2_UP on DMA1 S1 CH3.
    let mut s = machine();
    for (a, v) in [
        (0x40023830, 1 << 21),
        (0x40023840, 1),
        (0x4000000c, 256),
        (MEM, 0x44332211),
        (UP + 4, 4),
        (UP + 8, MEM),
        (UP + 12, MEM + 16),
        (UP + 16, MEM + 20),
        (UP + 20, 7),
        (UP, 3 << 25 | 0x44701),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    for i in 1..=12 {
        s.cpu_write32(0x40000014, 1).unwrap();
        s.run_until(mimop::time::Tick(i));
        if i == 4 {
            assert_ne!(s.cpu_read32(UP).unwrap() & (1 << 19), 0);
            s.cpu_write32(UP + 12, MEM + 24).unwrap();
        }
    }
    for offset in [16, 20, 24] {
        assert_eq!(s.cpu_read32(MEM + offset), Ok(0x44332211));
    }
}
