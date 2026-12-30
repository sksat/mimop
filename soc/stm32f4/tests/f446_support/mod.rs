use mimop_stm32f4::{f446::Stm32f446System as System, memory_map::*};

pub fn machine(code: &[u16]) -> System {
    let mut s = System::new(None);
    let bus = s.bus_mut();
    for (vector, value) in [
        (0, 0x2002_0000u32),
        (1, FLASH_BASE + 0x201),
        (15, FLASH_BASE + 0x221),
        (16 + 96, FLASH_BASE + 0x231),
    ] {
        bus.load_flash(vector * 4, &value.to_le_bytes());
    }
    // Non-stacked counters make exception delivery visible after return.
    for (offset, words) in [
        (0x200, code),
        (0x220, &[0x3501, 0x4770]),
        (0x230, &[0x3401, 0x4770]),
    ] {
        for (i, word) in words.iter().enumerate() {
            bus.load_flash(offset + 2 * i, &word.to_le_bytes());
        }
    }
    s.reset().unwrap();
    s
}

pub fn pll_r_poll() -> System {
    // The foreground STR switches SYSCLK during execution, then polls USART2_SR.
    let mut s = machine(&[0x6008, 0x6810, 0xe7fd]);
    let prescalers = (5 << 10) | (4 << 13);
    for (addr, value) in [
        (RCC_BASE + 0x40, (1 << 28) | (1 << 17)),
        (PWR_BASE, 0xc000),
        // HSI / 8 * 180, P /4 and R /2 distinguish the selected output.
        (RCC_BASE + 4, 0x2801_0008 | (180 << 6)),
        (RCC_BASE, 1 | (1 << 24)),
        (PWR_BASE, 0x1c000),
        (PWR_BASE, 0x3c000),
        (FLASH_INTERFACE_BASE, 5),
        (RCC_BASE + 8, prescalers),
        (RCC_BASE + 0x30, 1),
        (GPIOA_BASE, 2 << 4),
        (GPIOA_BASE + 0x20, 7 << 8),
        (USART2_BASE + 8, 100),
        (USART2_BASE + 12, 0x2008),
        (0xe000_e10c, 1),
        (0xe000_e460, 0x90),
    ] {
        s.cpu_write32(addr, value).unwrap();
    }
    s.cpu_mut().r[..3].copy_from_slice(&[prescalers | 3, RCC_BASE + 8, USART2_BASE]);
    s
}
