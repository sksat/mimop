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
