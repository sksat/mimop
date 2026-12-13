use essiun_stm32l476::memory_map::*;
use essiun_stm32l476::system::Stm32l476System;

pub fn program(words: &[u16]) -> Stm32l476System {
    let mut s = Stm32l476System::new(true);
    let bus = s.bus_mut();
    bus.load_flash(0, &0x2002_0000u32.to_le_bytes());
    bus.load_flash(4, &0x0800_01a1u32.to_le_bytes());
    for n in 2..16 + essiun_stm32l476::nvic::IRQ_COUNT {
        bus.load_flash(4 * n, &0x0800_0201u32.to_le_bytes());
    }
    for (i, w) in words.iter().enumerate() {
        bus.load_flash(0x1a0 + i * 2, &w.to_le_bytes());
    }
    bus.load_flash(0x200, &[0x00, 0xbf, 0x70, 0x47]); // nop; bx lr
    s.reset().unwrap();
    s
}

#[allow(dead_code)]
pub fn timer_irq(base: u32, bit: u32, irq: u32, ie: u32) -> Stm32l476System {
    let mut s = program(&[0xe7fe]);
    // The handler must acknowledge SR before exception return to avoid repending.
    s.bus_mut()
        .load_flash(0x200, &[0x08, 0x60, 0x01, 0x37, 0x70, 0x47]);
    s.cpu_mut().r[0] = 0;
    s.cpu_mut().r[1] = base + 16;
    s.cpu_mut().r[7] = 0;
    for (a, v) in [
        (RCC_BASE + 0x60, 1 << bit),
        (0xe000e100, 1 << irq),
        (base + 44, 99),
        (base + 52, 90),
        (base + 12, ie),
        (base, 1),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s
}
