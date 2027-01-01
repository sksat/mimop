use mimop::{board::Board as BoardTrait, state::SaveState, time::Tick};
use mimop_nucleo_h743zi2::NucleoH743zi2 as Board;
use mimop_stm32h743::{
    gpio::{PortId, reg},
    i2c::{I2cComponent, I2cId::*},
    spi::{
        SpiComponent,
        SpiId::{self, *},
    },
    usart::UsartId,
};
use mimop_testkit::firmware::{H743HalElfs, build_h743_hal};
use mimop_testkit::firmware_pins::{KnownBuild, check};
use std::sync::OnceLock;

fn firmware() -> Option<&'static H743HalElfs> {
    static ELFS: OnceLock<Option<H743HalElfs>> = OnceLock::new();
    ELFS.get_or_init(|| build_h743_hal(env!("CARGO_MANIFEST_DIR")))
        .as_ref()
}
fn boot(elf: &[u8]) -> Board {
    let mut b = Board::new();
    b.load_elf(elf).unwrap();
    b
}
fn run(b: &mut Board, t: u64) {
    b.run_until(Tick(t));
    assert!(!b.is_halted(), "{}", b.debug_summary());
}

fn edges(elf: &[u8], period: u64, with_input: bool) {
    let mut b = boot(elf);
    let mut seen_input = false;
    let mut last = 0;
    for on in [true, false, true, false, true] {
        if last != 0 {
            run(&mut b, last + period - 1);
            assert_ne!(b.leds()[1], on);
        }
        for _ in 0..10_000 {
            assert!(b.step_one(), "{}", b.debug_summary());
            seen_input |= b.soc().bus().gpio(PortId::E).config(reg::MODER) & 12 == 0;
            if b.leds()[1] == on {
                break;
            }
        }
        assert_eq!(b.leds()[1], on, "{}", b.debug_summary());
        assert_eq!(b.sys_clk_hz(), 100_000_000);
        let now = b.soc().current_tick().0;
        if last != 0 {
            assert!(
                (period..period + 500).contains(&(now - last)),
                "{}",
                now - last
            );
        }
        last = now;
    }
    assert_eq!(seen_input, with_input);
}

#[test]
fn blinky() {
    let Some(f) = firmware() else { return };
    // HAL 0.16 delay_us truncates 100 MHz / 8 MHz to 12 before
    // multiplying by 500000. The nominal 1 Hz waveform has 480 ms half-cycles.
    edges(&f.blinky, 48_000_000, false);
}

#[test]
fn gpio_with_input() {
    let Some(f) = firmware() else { return };
    edges(&f.gpio_with_input, 9_600_000, true);
}

#[test]
fn rcc() {
    let Some(f) = firmware() else { return };
    let mut b = boot(&f.rcc);
    run(&mut b, 20_000);
    let c = b.soc().bus().rcc().clocks();
    assert_eq!((c.sys_hz, c.hclk_hz), (100_000_000, 50_000_000));
}

#[test]
fn reset_reason() {
    let Some(f) = firmware() else { return };
    let mut b = boot(&f.reset_reason);
    run(&mut b, 20_000);
    assert_eq!(b.leds(), [false, false, true]);
    assert_eq!(b.soc().bus().rcc().read(0xd0), Some(0));
    run(&mut b, 960_050_000);
    assert_eq!(b.leds(), [true, false, false]);
}

#[test]
fn serial() {
    let Some(f) = firmware() else { return };
    let mut b = Board::new();
    // PC10/11 AF7 bypass the ST-LINK VCP on PD8/9. Loading directly
    // keeps the SoC frame queue instead of installing the PD8 drain.
    b.soc_mut().load_elf(&f.serial).unwrap();
    run(&mut b, 1_400_000);
    assert_eq!(b.sys_clk_hz(), 160_000_000);
    let c = b.soc().bus().gpio(PortId::C);
    assert_eq!(c.config(reg::AFRH) & 0xff00, 0x7700);
    assert_eq!(c.config(reg::MODER) >> 20 & 15, 10);
    let id = UsartId::Usart3;
    let frames = b.soc_mut().take_tx(id);
    assert_eq!(
        frames.iter().map(|f| f.data as u8).collect::<Vec<_>>(),
        b"Hello, world!\n"
    );
    let kernel = b.soc().bus().rcc().usart_hz(id).unwrap();
    let brr = b.snapshot().usart[id as usize].brr;
    assert!(brr.abs_diff(kernel / 19_200) <= 1);
    let frame_ticks = 10 * u64::from(brr) * b.sys_clk_hz() / u64::from(kernel);
    for pair in frames.windows(2) {
        assert_eq!(pair[1].end.0 - pair[0].end.0, frame_ticks);
    }
    for byte in [0x41, 0xa5] {
        assert!(b.soc_mut().inject_rx(id, byte));
        let end = b.soc().current_tick().0 + 100_000;
        run(&mut b, end);
        assert_eq!(
            b.soc_mut()
                .take_tx(id)
                .iter()
                .map(|f| f.data)
                .collect::<Vec<_>>(),
            [byte]
        );
    }
}

#[test]
fn vos0() {
    let Some(f) = firmware() else { return };
    let mut b = boot(&f.vos0);
    run(&mut b, 20000);
    let bus = b.soc().bus();
    assert_eq!(bus.pwr().vos(), 0);
    assert_eq!(bus.rcc().clocks().sys_hz, 480_000_000);
    assert_eq!(bus.rcc().clocks().hclk_hz, 240_000_000);
    assert_ne!(bus.rcc().read(0).unwrap() & (1 << 25), 0);
}

#[test]
fn tick_timer() {
    let Some(f) = firmware() else { return };
    let mut b = boot(&f.tick_timer);
    run(&mut b, 20000);
    let a = b.soc_mut().cpu_read32(0x40000024).unwrap();
    run(&mut b, 120000);
    assert_eq!(b.soc_mut().cpu_read32(0x40000024).unwrap() - a, 1000);
    assert_ne!(b.snapshot().scs.nvic_enabled[0] & (1 << 28), 0);
}

#[test]
fn blinky_timer() {
    let Some(f) = firmware() else { return };
    let mut b = boot(&f.blinky_timer);
    run(&mut b, 20000);
    assert!(b.leds()[1]);
    let hz = b.sys_clk_hz();
    run(&mut b, hz / 50);
    assert!(b.leds()[1]);
    run(&mut b, hz / 50 + 20000);
    assert!(!b.leds()[1]);
    run(&mut b, hz * 52 / 100 + 40000);
    assert!(b.leds()[1]);
}

#[test]
fn exti_interrupt() {
    use mimop::board_io::BoardInput;
    let Some(f) = firmware() else { return };
    let mut b = boot(&f.exti_interrupt);
    // A jumper from B1 (PC13) to the example's second input (PC5).
    let press = |board: &mut Board, down| {
        board.set_button("B1", down).unwrap();
        let level = board.soc().bus().gpio(PortId::C).external_inputs()[13];
        board.drive_gpio(32 + 5, level).unwrap();
    };
    press(&mut b, false);
    run(&mut b, 20000);
    assert_eq!(b.soc().gpio_levels(PortId::A) & 2, 0);
    press(&mut b, true);
    assert_ne!(b.snapshot().scs.nvic_pending[0] & (1 << 23), 0);
    run(&mut b, 21000);
    assert_ne!(b.soc().gpio_levels(PortId::A) & 2, 0);
}

#[test]
fn fractional_pll() {
    use mimop_stm32h743::rcc::Output;
    let Some(f) = firmware() else { return };
    // The example programs P and FRACN before rejecting Q and R dividers >128.
    let mut original = boot(&f.fractional_pll);
    run(&mut original, 30000);
    let programmed = original.soc().bus().rcc();
    assert_ne!(programmed.read(0x3c), Some(0));
    assert_eq!(programmed.pll_output(2, Output::P), None);
    let mut b = boot(&f.fractional_p);
    run(&mut b, 30000);
    let r = b.soc().bus().rcc();
    assert_eq!(r.clocks().sys_hz, 100_000_000);
    let (n, d) = r.pll_output(2, Output::P).unwrap();
    assert!((12288000..12288100).contains(&(n / d)), "{n}/{d}");
    assert_eq!(r.read(0x3c), programmed.read(0x3c));
    assert_eq!(
        r.read(0x38).unwrap() & 0xffff,
        programmed.read(0x38).unwrap() & 0xffff
    );
}

#[test]
fn dma() {
    let Some(f) = firmware() else { return };
    let mut b = boot(&f.dma);
    run(&mut b, 30000);
    assert_ne!(b.soc_mut().cpu_read32(0x40020004).unwrap() & 32, 0);
    let bus = b.soc().bus();
    let src = bus.memory_slice(0x38000000, 80).unwrap();
    assert_ne!(src, [0; 80]);
    assert_eq!(src, bus.memory_slice(0x24000000, 80).unwrap());
    // With logging off, the successful assert_eq! leads to a NOP loop.
    for _ in 0..8 {
        if b.soc().peek(b.snapshot().cpu.pc, 2) == Some(0xbf00) {
            return;
        }
        assert!(b.step_one());
    }
    panic!("DMA did not reach the success loop: {}", b.debug_summary());
}

#[test]
fn cache480() {
    let Some(f) = firmware() else { return };
    let mut b = boot(&f.cache480);
    let mut last = 0;
    let mut intervals = Vec::new();
    for level in [true, false, true, false] {
        if last != 0 {
            run(&mut b, last + 480_000);
        }
        assert_ne!(b.leds()[0], level);
        for _ in 0..100_000 {
            assert!(b.step_one(), "{}", b.debug_summary());
            if b.leds()[0] == level {
                break;
            }
        }
        assert_eq!(b.leds()[0], level, "{}", b.debug_summary());
        let now = b.soc().current_tick().0;
        if last != 0 {
            assert!((480_000..480_500).contains(&(now - last)));
            intervals.push(now - last);
        }
        last = now;
    }
    check(
        "cache480",
        &f.cache480,
        &[KnownBuild {
            fingerprint: "eb9ee0bad82cf3e6",
            toolchain: "rustc 1.90.0 (1159e78c4 2025-09-14), Arch Linux local CARGO_HOME",
            values: &[("high_1", 480062), ("low", 480056), ("high_2", 480056)],
        }],
        &[
            ("high_1", intervals[0]),
            ("low", intervals[1]),
            ("high_2", intervals[2]),
        ],
    );
    assert_eq!(b.snapshot().scs.ccr & 0x30000, 0x30000);
    assert_eq!(b.soc().bus().pwr().vos(), 0);
    assert_eq!(b.sys_clk_hz(), 480_000_000);
    assert_eq!(b.drain_uart_tx(0), b"480 MHz\r\n");
}

fn mdma_success(name: &str, elf: &[u8], channel: u32, fingerprint: &str, idle: u64) {
    let mut b = boot(elf);
    run(&mut b, 100000);
    assert_eq!(
        b.soc_mut().cpu_read32(0x52000054 + 64 * channel).unwrap() & 0x1ffff,
        0
    );
    for _ in 0..8 {
        let pc = b.snapshot().cpu.pc;
        if b.soc().peek(pc, 2) == Some(0xbf00) {
            check(
                name,
                elf,
                &[KnownBuild {
                    fingerprint,
                    toolchain: "rustc 1.90.0 (1159e78c4 2025-09-14)",
                    values: &[("idle", idle)],
                }],
                &[("idle", pc as u64)],
            );
            return;
        }
        assert!(b.step_one());
    }
    panic!("{name} did not reach success loop {}", b.debug_summary());
}

#[test]
fn mdma() {
    if let Some(f) = firmware() {
        mdma_success("mdma", &f.mdma, 1, "d2468a20f62d66ec", 0x0800_314a)
    }
}

#[test]
fn mdma_bursts() {
    if let Some(f) = firmware() {
        mdma_success(
            "mdma_bursts",
            &f.mdma_bursts,
            2,
            "d39583dc2f4782ab",
            0x0800_35d2,
        )
    }
}

fn assert_af(b: &Board, port: PortId, pins: &[usize], af: u32) {
    let gpio = b.soc().bus().gpio(port);
    for &pin in pins {
        let afr = if pin < 8 { reg::AFRL } else { reg::AFRH };
        assert_eq!(gpio.config(reg::MODER) >> (2 * pin) & 3, 2);
        assert_eq!(gpio.config(afr) >> (4 * (pin % 8)) & 15, af);
    }
}

fn replay_from(b: &Board) -> Board {
    let mut copy = Board::new();
    copy.restore_state(&b.save_state().unwrap()).unwrap();
    copy
}

fn same_run(b: &Board, mut copy: Board) {
    copy.run_until(b.soc().current_tick());
    let left = copy.save_state().unwrap();
    let right = b.save_state().unwrap();
    assert!(left == right, "{}", copy.debug_summary());
}

fn spi_regs(b: &Board, id: SpiId) -> (&[u8], Option<(u8, bool)>) {
    let SpiComponent::RegisterFile { regs, command } = &b.spi_port(id).components()[0].model else {
        panic!()
    };
    (regs.as_flattened(), *command)
}

#[test]
fn bus_spi() {
    let Some(f) = firmware() else { return };
    for (elf, id, frames) in [
        (&f.spi, Spi3, false),
        (&f.spi_hardware_cs, Spi1, false),
        (&f.spi_send_frames, Spi1, true),
    ] {
        let mut b = boot(elf);
        let cs = (id == Spi1).then_some((PortId::A, 4));
        b.attach_spi_component(id, SpiComponent::register_file(), cs);
        let mut ends = Vec::new();
        let mut copy = None;
        let mut selections = 0;
        let mut active = false;
        while b.soc().current_tick().0 < 8000 {
            let due = b.soc().bus().next_event();
            assert!(b.step_one(), "{}", b.debug_summary());
            let selected = b.spi_port(id).components()[0].selected;
            if id == Spi1 && !frames && active && !selected {
                // RM0433 §50.11.1. The endless HAL example restarts directly
                // after CSUSP. Verify its diagnostic before supplying the
                // missing suspension acknowledgement and SPE cycle for echo.
                use mimop_stm32h743::spi::{bit::*, reg::*};
                same_run(&b, copy.take().unwrap());
                let mut original = replay_from(&b);
                original.run_until(Tick(8000));
                assert!(original.soc().halt_reason().is_some_and(|reason| {
                    reason.contains("SPI1 CSTART before disable after CSUSP")
                }));
                let soc = b.soc_mut();
                let base = id.base();
                assert_ne!(soc.cpu_read32(base + SR).unwrap() & SR_SUSP, 0);
                let control = soc.cpu_read32(base + CR1).unwrap();
                soc.cpu_write32(base + IFCR, IFCR_SUSPC).unwrap();
                soc.cpu_write32(base + CR1, control & !CR1_SPE).unwrap();
                soc.cpu_write32(base + CR1, control).unwrap();
            }
            if selected && !active && b.soc().bus().next_event().is_some() {
                selections += 1;
            }
            active = selected && (active || b.soc().bus().next_event().is_some());
            if due == Some(b.soc().current_tick()) {
                ends.push(b.soc().current_tick().0);
            }
            if copy.is_none() && active {
                copy = Some(replay_from(&b));
            }
        }
        same_run(&b, copy.unwrap());
        let (regs, command) = spi_regs(&b, id);
        // 96 MHz CPU, PLL1Q / 16 = 3 MHz. HAL rounds 1 us up to four SCK periods.
        let ticks = if cs.is_some() { 384 } else { 256 };
        if frames {
            // end_transaction requests CSUSP while the first byte is shifting.
            // The next setup disables SPE and discards the two queued bytes.
            assert_eq!(ends.len(), 1 + 3 + 7);
            for burst in [&ends[1..4], &ends[4..]] {
                assert!(burst.windows(2).all(|w| w[1] - w[0] == ticks));
            }
            assert_eq!(&regs[..6], &[1, 2, 3, 4, 5, 6]);
            assert_eq!(command, None);
            assert!(!b.spi_port(id).components()[0].selected);
        } else {
            assert!(ends.len() >= 6);
            assert_eq!(&regs[17..19], &[0x22, 0x33]);
            assert_eq!(ends[1] - ends[0], ticks);
            assert_eq!(ends[2] - ends[1], ticks);
            assert!(command.is_some());
        }
        if cs.is_some() {
            assert_af(&b, PortId::A, &[4, 5, 6, 7], 5);
            assert_eq!(selections, if frames { 3 } else { 2 });
        } else {
            assert_af(&b, PortId::C, &[10, 11, 12], 6);
        }
    }
}

#[test]
fn bus_spi_dma() {
    let Some(f) = firmware() else { return };
    let mut b = boot(&f.spi_dma);
    b.attach_spi_component(Spi2, SpiComponent::register_file(), None);
    let mut ends = Vec::new();
    let mut sent = Vec::new();
    while ends.len() < 10 && b.soc().current_tick().0 < 300_000 {
        // The example initializes 16 bytes past LONG_BUFFER. Depending on the
        // order of the two buffers, that overwrites the first transfer, as on
        // a real board, so take the bytes that the DMA is about to send.
        let source = b.soc_mut().cpu_read32(0x4002_001c).unwrap();
        if sent.is_empty() && source != 0 {
            sent = b.soc().bus().memory_slice(source, 10).unwrap().to_vec();
        }
        let due = b.soc().bus().next_event();
        assert!(b.step_one(), "{}", b.debug_summary());
        if due == Some(b.soc().current_tick()) {
            ends.push(b.soc().current_tick().0);
        }
    }
    assert_af(&b, PortId::A, &[11, 12], 5);
    assert_af(&b, PortId::C, &[2, 3], 5);
    assert_eq!(ends.len(), 10);
    // The 1 MHz request rounds down to PLL1Q / 256.
    assert!(ends.windows(2).all(|w| w[1] - w[0] == 2048));
    let first = usize::from(sent[0]);
    assert_eq!(&spi_regs(&b, Spi2).0[first..first + 9], &sent[1..]);
    let end = ends[9] + 0x20010 * 2048;
    run(&mut b, end - 1024);
    let copy = replay_from(&b);
    run(&mut b, end + 5000);
    same_run(&b, copy);
    let (regs, command) = spi_regs(&b, Spi2);
    assert_eq!(command, Some((sent[0].wrapping_add(25), false)));
    // The final 64 little-endian words wrap around the 256-byte register file.
    for i in 0x7fc4u32..0x8004 {
        for (offset, byte) in i.to_le_bytes().into_iter().enumerate() {
            assert_eq!(regs[(first + 9 + 4 * i as usize + offset) % 256], byte);
        }
    }
    let s = b.soc_mut();
    assert_eq!(s.cpu_read32(0x40020014), Ok(0));
    assert_eq!(s.cpu_read32(0x40020010).unwrap() & 1, 0);
    assert_ne!(s.cpu_read32(Spi2.base() + 20).unwrap() & 0x1000, 0);
}

#[test]
fn bus_i2c() {
    let Some(f) = firmware() else { return };
    let mut b = boot(&f.i2c);
    let mut dev = I2cComponent::register_file(0x76);
    let I2cComponent::RegisterFile { regs, .. } = &mut dev else {
        panic!()
    };
    regs[0x11] = 0xbe;
    b.attach_i2c_component(I2c1, dev);
    run(&mut b, 20_000);
    assert_af(&b, PortId::B, &[8, 9], 4);
    let copy = replay_from(&b);
    for _ in 0..40000 {
        assert!(b.step_one(), "{}", b.debug_summary());
        if matches!(
            b.i2c_port(I2c1).components()[0],
            I2cComponent::RegisterFile { pointer: 18, .. }
        ) && b.soc().cpu().r[..13].contains(&0xbe)
        {
            same_run(&b, copy);
            return;
        }
    }
    panic!("{}", b.debug_summary());
}

#[test]
fn bus_i2c4_bdma() {
    const NVIC_ICER2: u32 = 0xe000_e188;
    const NVIC_ISER2: u32 = 0xe000_e108;
    const BDMA_CCR0: u32 = 0x5802_5408;
    const BDMA_NDTR0: u32 = 0x5802_540c;
    const BDMA_CPAR0: u32 = 0x5802_5410;
    const BDMA_CMAR0: u32 = 0x5802_5414;
    const I2C4_CR1: u32 = I2c4.base();
    const I2C4_CR2: u32 = I2c4.base() + 4;
    const SRAM4: u32 = 0x3800_0000;
    let Some(f) = firmware() else { return };
    let mut b = boot(&f.i2c4_bdma);
    let mut device = I2cComponent::register_file(0x5d);
    if let I2cComponent::RegisterFile { regs, .. } = &mut device {
        for (reg, value) in regs[0x42..0x4c].iter_mut().zip(0xbe..0xc8) {
            *reg = value;
        }
    }
    b.attach_i2c_component(I2c4, device);
    run(&mut b, 10_000);
    assert_af(&b, PortId::D, &[12, 13], 4);
    // STOPIE is already armed for the setup write. Its handler never returns.
    let mut native = replay_from(&b);
    run(&mut native, 80_000);
    assert_eq!(native.soc().cpu().exception_number, 16 + 95);
    assert_eq!(native.soc_mut().cpu_read32(0x5802540c), Ok(10));
    assert_ne!(
        native.soc_mut().cpu_read32(I2c4.base() + 24).unwrap() & 32,
        0
    );

    // Mask I2C4_EV to reach the autonomous read without altering the ELF.
    b.soc_mut().cpu_write32(NVIC_ICER2, 1 << 31).unwrap();
    // RM0433 §8.7, RCC_D3AMR. The example leaves the SRAM4 clock off in CStop.
    let mut gated = replay_from(&b);
    gated.run_until(Tick(100_000));
    assert!(
        gated
            .soc()
            .halt_reason()
            .is_some_and(|r| r.contains("SRAM4AMEN"))
    );
    let gates = b.soc_mut().cpu_read32(0x580244a8).unwrap();
    b.soc_mut()
        .cpu_write32(0x580244a8, gates | (1 << 29))
        .unwrap();
    let copy = replay_from(&b);
    let mut read_start = None;
    while !b.is_halted()
        && b.soc().current_tick().0 < 600_000
        && b.soc_mut().cpu_read32(BDMA_NDTR0) != Ok(0)
    {
        b.step_one();
        let reading = b.soc_mut().cpu_read32(I2C4_CR2).unwrap() & (1 << 10) != 0;
        if reading && read_start.is_none() {
            read_start = Some(b.soc().current_tick().0);
        }
    }
    // The read finishes while the CPU stays in CStop at the example's WFI loop.
    let read_end = b.soc().current_tick().0;
    assert_eq!(read_end - read_start.unwrap(), 198_399);
    let wfi_pc = b.soc().cpu().pc();
    assert_eq!(
        b.soc().snapshot().power,
        mimop_stm32h743::sleep::PowerState::StopRunD3
    );
    same_run(&b, copy);
    let I2cComponent::RegisterFile { regs, .. } = &b.i2c_port(I2c4).components()[0] else {
        panic!()
    };
    assert_eq!(regs[0x41], 0xe4);
    let mut read = |a| b.soc_mut().cpu_read32(a).unwrap();
    assert_eq!(read(0x580244a8) & 0x81, 0x81);
    assert_ne!(read(0x58024508) & (1 << 21), 0);
    assert_ne!(read(0x5802451c) & 128, 0);
    assert_eq!(read(0x58025800) & 127, 13);
    assert_eq!(read(BDMA_CCR0) & 1, 1);
    assert_eq!(read(BDMA_NDTR0), 0);
    assert_eq!(read(BDMA_CPAR0), I2c4.base() + 36);
    assert_eq!(read(BDMA_CMAR0), SRAM4);
    assert_eq!(read(I2C4_CR1) & 0x8001, 0x8001);
    assert_eq!(read(I2C4_CR2) & 0xff07ff, 0x0a04ba);
    // AUTOEND ended the read with STOP; STOPF waits for the masked handler.
    assert_ne!(read(I2c4.base() + 24) & 32, 0);
    assert_eq!(
        b.soc().bus().memory_slice(SRAM4, 10).unwrap(),
        &[0xbe, 0xbf, 0xc0, 0xc1, 0xc2, 0xc3, 0xc4, 0xc5, 0xc6, 0xc7]
    );

    b.soc_mut().cpu_write32(NVIC_ISER2, 1 << 31).unwrap();
    let copy = replay_from(&b);
    assert!(b.step_one());
    assert_eq!(b.soc().current_tick(), Tick(read_end + 1));
    assert_eq!(b.soc().cpu().exception_number, 16 + 95);
    assert_eq!(
        b.soc().snapshot().power,
        mimop_stm32h743::sleep::PowerState::Run
    );
    // RUN_D3 kept the system in Run, so no STOPF.
    assert_eq!(b.soc_mut().cpu_read32(0x5802_4810).unwrap() & 32, 0);
    // The handler's `buffer[0] == 0xBE` assertion passes and it parks in its nop loop.
    run(&mut b, 300_000);
    assert!(!b.is_halted(), "{}", b.debug_summary());
    assert_eq!(b.soc().cpu().exception_number, 16 + 95);
    assert_ne!(b.soc().cpu().pc(), wfi_pc);
    same_run(&b, copy);
}

#[test]
fn flash() {
    let Some(f) = firmware() else { return };
    let mut b = boot(&f.flash);
    // Make skipped erases observable even outside the payloads.
    b.soc_mut()
        .bus_mut()
        .load_flash(0xe0000, &vec![0; 9 * 128 * 1024]);
    // HAL sets zero wait states before lowering HCLK. RM0433 Table 17
    // permits only 45 MHz at VOS3 until the prescaler takes effect.
    b.run_until_clock_change(Tick(10_000));
    assert_eq!(b.sys_clk_hz(), 50_000_000);
    let warnings = b.op_limit_warnings();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(
        warnings[0].contains(
            "FLASH_ACR latency below HCLK requirement (HCLK 64000000 Hz, VOS 3, latency 0)"
        )
    );
    b.soc_mut()
        .set_op_limit_policy(mimop::board::OpLimitPolicy::Strict);
    let start = b.current_tick().0;
    // DS12110 Table 140, x64. HAL erases each sector separately at 50 MHz.
    let sector = 50 * 1_000_000;
    let program = 50 * 512 * 100;
    let operations = (1 + 8) * sector + 2 * program;
    // Allow 32 instructions per payload byte for setup, copies, polling and comparisons.
    let overhead = 32 * 2 * 16 * 1024;
    run(&mut b, start + operations - 8);
    // The final loop calls __nop. Require a second lap at the same PC.
    let mut last_nop = None;
    loop {
        let now = b.current_tick().0;
        assert!(now - start < operations + overhead, "{}", b.debug_summary());
        let pc = b.soc().cpu().pc();
        if b.soc().peek(pc, 2) == Some(0xbf00) {
            if last_nop == Some((pc, now - 4)) {
                assert!(now - 4 - start >= operations);
                break;
            }
            last_nop = Some((pc, now));
        }
        assert!(b.step_one(), "{}", b.debug_summary());
    }
    // Fetches stall on bank 1. Each initiating store accounts for one tick.
    let stalls = b.current_tick().0 - b.soc().executed_instructions();
    assert_eq!(stalls, sector + program - (1 + 512));
    let bus = b.soc().bus();
    for (base, offset, len) in [
        (0x080e0000, 112 * 1024, 128 * 1024),
        (0x08100000, 256, 1024 * 1024),
    ] {
        let bytes = bus.memory_slice(base, len).unwrap();
        assert!(bytes[..offset].iter().all(|&v| v == 255));
        for (i, &byte) in bytes[offset..offset + 16384].iter().enumerate() {
            assert_eq!(byte, (i % 100) as u8, "{base:#x} + {offset} + {i}");
        }
        assert!(bytes[offset + 16384..].iter().all(|&v| v == 255));
    }
}

#[test]
fn adc_step_equivalence() {
    use mimop::board_io::BoardInput;
    let Some(f) = firmware() else { return };
    let mut fast = boot(&f.adc);
    fast.set_adc_voltage(10, 1.65).unwrap();
    // After calibration the example polls ADC1 in a loop. Change the
    // voltage across the checkpoint so a stale DR cannot satisfy the test.
    run(&mut fast, 12_000_000);
    assert_eq!(fast.soc().peek(0x4002_2040, 4), Some(32768));
    fast.set_adc_voltage(10, 0.825).unwrap();
    let mut step = replay_from(&fast);
    for _ in 0..300_000 {
        assert!(step.step_one(), "{}", step.debug_summary());
    }
    run(&mut fast, 12_300_000);
    assert_eq!(fast.soc().peek(0x4002_2040, 4), Some(16384));
    assert_eq!(step.current_tick(), fast.current_tick());
    same_run(&fast, step);
}

#[test]
fn adc_readings() {
    use mimop::board_io::BoardInput;
    let Some(f) = firmware() else { return };
    const ADC1: u32 = 0x4002_2000;
    const ADC2: u32 = ADC1 + 0x100;
    const ADC3: u32 = 0x5802_6000;
    for (elf, inputs, expected) in [
        (
            &f.adc12,
            &[(12, 0.825), (13, 2.475)][..],
            &[(ADC1, 16384), (ADC2, 49152)][..],
        ),
        (
            &f.adc12_parallel,
            &[(18, 2.475), (19, 0.825)],
            &[(ADC1, 49152), (ADC2, 16384)],
        ),
        (&f.temperature, &[], &[(ADC3, 620 * 65536 / 3300)]),
    ] {
        let mut b = boot(elf);
        for &(ch, v) in inputs {
            b.set_adc_voltage(ch, v).unwrap();
        }
        run(&mut b, 20_000_000);
        for &(base, value) in expected {
            assert_eq!(
                b.soc().peek(base + 0x40, 4),
                Some(value),
                "{base:x} {}",
                b.debug_summary()
            );
        }
    }
}

#[test]
fn adc_dma() {
    use mimop::board_io::BoardInput;
    let Some(f) = firmware() else { return };
    let mut b = boot(&f.adc_dma);
    b.set_adc_voltage(10, 1.65).unwrap();
    // 2 MHz ADC at 400 MHz SYSCLK, 165010 calibration clocks and
    // 32768 conversions of 32.5 + 8.5 clocks (RM0433 §25.4).
    run(&mut b, 310_000_000);
    for address in (0x2400_0000..0x2401_0000).step_by(4) {
        assert_eq!(
            b.soc().peek(address, 4),
            Some(0x8000_8000),
            "{address:x} {}",
            b.debug_summary()
        );
    }
}

use mimop::board::BoardSignals as _;

#[test]
fn half_duplex() {
    let Some(f) = firmware() else { return };
    let mut b = Board::new();
    let s = b.soc_mut();
    s.load_elf(&f.half_duplex).unwrap();
    s.run_until(Tick(1_000_000));
    assert_eq!(s.halt_reason(), None);
    let id = mimop_stm32h743::usart::UsartId::Usart3;
    assert!(s.bus().usart(id).single_wire());
    assert_eq!(
        s.take_tx(id)
            .iter()
            .map(|f| f.data as u8)
            .collect::<Vec<_>>(),
        b"H"
    );
}

// RM0433 §§26.4, 26.7. The first breakpoint follows the calibrated PA4 write.
#[test]
fn calibrated_dac_output() {
    use mimop::board_io::BoardSignals;
    if firmware().is_none() {
        return;
    }
    let elf = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/firmware-hal/target/thumbv7em-none-eabihf/release/dac"),
    )
    .unwrap();
    let mut b = boot(&elf);
    b.run_until(Tick(1_000_000));
    assert_eq!(
        b.soc_mut().cpu_read32(0x4000_7408),
        Ok(2058),
        "{}",
        b.debug_summary()
    );
    assert_eq!(b.soc_mut().cpu_read32(0x4000_7438).unwrap() & 31, 16);
    // BKPT freezes the CPU immediately after the store. Let the APB transfer finish.
    let t = Tick(b.current_tick().0 + 4);
    b.soc_mut().bus_mut().sync(t);
    assert_eq!(b.analog_output_millivolts(4), Some(1658));
}

#[test]
fn dma_pipeline() {
    // RM0433 §§14–18. Compare the padded RGB565 blit independently of DMA2D.
    use mimop::board_io::BoardInput;
    let Some(f) = firmware() else { return };
    let mut b = boot(&f.dma_pipeline);
    b.attach_spi_component(Spi4, SpiComponent::Loopback, None);
    b.set_adc_voltage(10, 1.65).unwrap();
    run(&mut b, 1_000_000);
    let word = |off| b.soc().peek(0x24000000 + off, 4);
    assert_eq!(word(0), Some(5), "{}", b.debug_summary());
    for off in [4, 8, 12] {
        assert_eq!(word(off), Some(0x80008000));
    }
    assert_eq!(word(16), Some(0x44434241));
    assert_eq!(word(20), Some(0x4141));
    for i in 0..64u32 {
        let p = (i * 1237) & 65535;
        let (r, g, b) = (p >> 11, (p >> 5) & 63, p & 31);
        let pixel = 0xff000000 | (r * 8 + r / 4) << 16 | (g * 4 + g / 16) << 8 | (b * 8 + b / 4);
        assert_eq!(word(512 + 4 * (i + i / 8)), Some(pixel), "pixel {i}");
    }
    assert_eq!(b.drain_uart_tx(0), b"ABCDEFGHIJKLMNOP");
}

// RM0433 §§50.9.7–9. A packed stereo pair is drained before CSUSP takes effect.
#[test]
fn bus_i2s() {
    let Some(f) = firmware() else { return };
    let mut b = boot(&f.i2s);
    use mimop::board_io::BoardInput;
    b.attach_bus_component(&"audio,ck=PA5,ws=PA4,sdout=PA7,i2s=1".parse().unwrap())
        .unwrap();
    assert!(!b.bus_components()[0].routed);
    run(&mut b, 10000);
    assert!(b.bus_components()[0].ever_routed);
    let port = b.soc_mut().bus_mut().audio_port(Spi1).unwrap();
    let left = port.take().unwrap();
    let right = port.take().unwrap();
    assert_eq!((left.channel, left.value), (0, -2));
    assert_eq!((right.channel, right.value), (1, 0x1234));
    assert_eq!(right.tick.0 - left.tick.0, 64);
    assert!(port.take().is_none());
}
