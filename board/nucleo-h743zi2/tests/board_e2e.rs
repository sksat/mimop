mod common;
use common::*;
use essiun_core::{
    board::MmioPolicy,
    board_io::{BoardInput, BoardSignals},
};

fn transcript(b: &mut Board, expected: &[u8], ticks: u64) {
    let frames = b.take_vcp_tx();
    assert_eq!(
        frames.iter().map(|f| f.data as u8).collect::<Vec<_>>(),
        expected
    );
    for pair in frames.windows(2) {
        assert_eq!(pair[1].end.0 - pair[0].end.0, ticks);
    }
    let line = b.uart_tx_line_config(0).unwrap();
    assert_eq!(
        (
            line.bit_ticks_num,
            line.bit_ticks_den,
            line.data_bits,
            line.stop_bits
        ),
        (ticks / 10, 1, 8, 1)
    );
}

#[test]
fn hello() {
    for pressed in [true, false] {
        let Some(mut b) = boot("hello") else { return };
        b.set_button("B1", pressed).unwrap();
        let mut edges = 0;
        let mut last = false;
        for _ in 0..50000 {
            assert!(b.step_one(), "{}", b.debug_summary());
            if b.led_on() != last {
                edges += 1;
                last = !last;
            }
        }
        assert_eq!(edges, 6);
        run(&mut b, 100000);
        assert_eq!(b.sys_clk_hz(), 64000000);
        transcript(
            &mut b,
            if pressed {
                b"hello\r\n1\r\n"
            } else {
                b"hello\r\n0\r\n"
            },
            5560,
        );
    }
}

#[test]
fn pll_and_systick() {
    for (name, hz, brr, line) in [
        ("clock400", 400000000, 868, b"clock400\r\n"),
        ("clock480", 480000000, 1042, b"clock480\r\n"),
    ] {
        let Some(mut b) = boot(name) else { return };
        run(&mut b, hz / 1000);
        assert_eq!(b.sys_clk_hz(), hz);
        assert_eq!(b.snapshot().syscfg_pwrcr, u32::from(name == "clock480"));
        let c = b.soc().bus().rcc().clocks();
        assert_eq!(
            [c.pclk1_hz, c.pclk2_hz, c.pclk3_hz, c.pclk4_hz],
            [hz as u32 / 4; 4]
        );
        transcript(&mut b, line, 40 * brr);
        let period = hz / 1000;
        let mut last = None;
        for (i, pressed) in [false, true, false].into_iter().enumerate() {
            b.set_button("B1", pressed).unwrap();
            run(&mut b, (i as u64 + 1) * period);
            let tick = edge(&mut b);
            if let Some(prev) = last {
                assert_eq!(tick - prev, period);
            }
            last = Some(tick);
            run(&mut b, tick + 50000);
            assert_eq!(b.soc().peek(0x20000000, 4), Some(i as u32 + 1));
            assert_eq!(b.drain_uart_tx(0), [if pressed { b'1' } else { b'0' }]);
        }
    }
}

#[test]
fn clock_violations() {
    for (name, reason) in [("bad_flash", "FLASH_ACR latency"), ("bad_vos", "VOS")] {
        let Some(mut b) = boot(name) else { return };
        b.soc_mut()
            .set_op_limit_policy(essiun_core::board::OpLimitPolicy::Strict);
        b.run_until(Tick(1000));
        assert!(
            b.halt_reason().is_some_and(|r| r.contains(reason)),
            "{}",
            b.debug_summary()
        );
    }
}

#[test]
fn cache_and_fp() {
    for (name, msg) in [
        ("cache", &b"cache\r\nB"[..]),
        (
            "fpu",
            b"C0400000 C0400000 3FA00000 FFFFFFFD C0200000 3FA00000\r\n",
        ),
    ] {
        let Some(mut b) = boot(name) else { return };
        run(&mut b, 400000);
        assert_eq!(b.drain_uart_tx(0), msg);
        if name == "cache" {
            assert_eq!(b.snapshot().scs.ccr & 0x30000, 0x30000);
        }
    }
}
#[test]
fn double_precision_vcp_transcript() {
    let Some(mut b) = boot("fpu_dp") else { return };
    run(&mut b, 250_000);
    transcript(&mut b, b"400AAAAA AAAAAAAB 3FFD363D 1848DCBF\r\n", 5560);
}
#[test]
fn lptim1_policy() {
    let Some(mut b) = boot("unmodelled") else {
        return;
    };
    let mut lenient = b.fork().unwrap();
    b.run_until(Tick(100));
    assert!(
        b.halt_reason()
            .unwrap()
            .contains("unmodelled silicon LPTIM1")
    );
    lenient.set_mmio_policy(MmioPolicy::Lenient).unwrap();
    run(&mut lenient, 50000);
    assert_eq!(lenient.drain_uart_tx(0), b"L");
    assert_eq!(lenient.lenient_mmio_warnings().len(), 1);
}

fn edge(b: &mut Board) -> u64 {
    let initial = b.led_on();
    for _ in 0..256 {
        assert!(b.step_one(), "{}", b.debug_summary());
        if b.led_on() != initial {
            return b.current_tick().0;
        }
    }
    panic!("missing LD1 edge {}", b.debug_summary())
}

#[test]
fn tim2_irq_period() {
    for (name, period) in [("tim64", 64000), ("tim400", 400000)] {
        let Some(mut b) = boot(name) else { return };
        let mut last = 0;
        for n in 1..=4 {
            run(&mut b, n * period);
            let tick = edge(&mut b);
            if n > 1 {
                assert_eq!(tick - last, period);
            }
            last = tick;
        }
    }
}

#[test]
fn b1_interrupt() {
    let Some(mut b) = boot("exti") else { return };
    run(&mut b, 20000);
    for on in [true, false] {
        b.set_button("B1", true).unwrap();
        assert_ne!(b.snapshot().scs.nvic_pending[1] & 256, 0);
        let tick = edge(&mut b);
        assert_eq!(b.led_on(), on);
        b.set_button("B1", false).unwrap();
        run(&mut b, tick + 20000);
        assert_eq!(b.led_on(), on);
        assert_eq!(b.drain_uart_tx(0), b"B");
    }
}

#[test]
fn bdma() {
    let Some(mut b) = boot("bdma") else { return };
    run(&mut b, 100000);
    transcript(&mut b, b"BDMA", 5560);
    assert!(
        b.soc()
            .bus()
            .lpuart1_routed(essiun_stm32h743::gpio::PortId::B, 6)
    );
    let tx = b
        .soc_mut()
        .take_tx(essiun_stm32h743::usart::UsartId::Lpuart1);
    assert_eq!(tx.iter().map(|f| f.data as u8).collect::<Vec<_>>(), b"BDMA");
    let deadline = |n: u64| (n * 123450 * 32 * 3 * 8192).div_ceil(256 * (200 * 8192 + 1235));
    for (i, f) in tx.iter().enumerate() {
        assert_eq!(f.end.0 - tx[0].end.0, deadline(i as u64 + 2) - deadline(2));
    }
}

#[test]
fn mdma() {
    let Some(mut b) = boot("mdma") else { return };
    run(&mut b, 100000);
    transcript(&mut b, b"MDMA", 5560);
}

#[test]
fn mpu_loop() {
    check_memory_loop("mpu_loop", 5);
}

#[test]
fn mem_loop() {
    check_memory_loop("mem_loop", 0);
}

fn check_memory_loop(name: &str, ctrl: u32) {
    let Some(mut b) = boot(name) else {
        return;
    };
    run(&mut b, 1000);
    assert_eq!(b.soc_mut().cpu_read32(0xe000_ed94), Ok(ctrl));
    let first = b.soc().peek(0x2000_0000, 4).unwrap();
    run(&mut b, 2000);
    assert_ne!(b.soc().peek(0x2000_0000, 4).unwrap(), first);
}

#[test]
fn mdma_loop() {
    let Some(mut b) = boot("mdma_loop") else {
        return;
    };
    run(&mut b, 2000);
    let first = b.soc().peek(0x2000_03fc, 4).unwrap();
    assert!(first > 1);
    run(&mut b, 4000);
    assert!(b.soc().peek(0x2000_03fc, 4).unwrap() > first);
}

#[test]
fn mb1364_hello_is_identical() {
    let Some(elf) = essiun_testkit::firmware::build_h743_asm(env!("CARGO_MANIFEST_DIR"), "hello")
    else {
        return;
    };
    let mut a = Board::new();
    let mut b = essiun_nucleo_h743zi2::NucleoH753ziSystem::new();
    a.load_elf(&elf).unwrap();
    b.load_elf(&elf).unwrap();
    assert_eq!(b.board_name(), "nucleo-h753zi");
    assert_eq!(b.soc().peek(0x1ff1_e8c0, 4), Some(0x4837_3533));
    run(&mut a, 100000);
    b.run_until(Tick(100000));
    assert!(!b.is_halted());
    assert_eq!(a.current_tick(), b.current_tick());
    let frames = a.take_vcp_tx();
    assert!(!frames.is_empty());
    assert_eq!(frames, b.take_vcp_tx());
}

#[test]
fn ethernet_host() {
    use essiun_core::ethernet::PushError;
    let mut board = Board::new();
    let input: &mut dyn BoardInput = &mut board;
    assert!(input.input_capabilities().ethernet);
    let host = input.ethernet().unwrap();
    assert!(!host.cable_plugged());
    host.set_cable(true);
    assert!(host.cable_plugged());
    host.push_frame(vec![0; 60]).unwrap();
    assert!(host.take_frames().is_empty());
    host.set_cable(false);
    assert_eq!(host.push_frame(vec![0; 60]), Err(PushError::Unplugged));
}

#[test]
fn clock_boundaries() {
    use essiun_core::state::SaveState;
    let Some(mut step) = boot("clock400") else {
        return;
    };
    let mut timed = step.fork().unwrap();
    let mut full = step.fork().unwrap();
    let limit = Tick(5000);
    while step.current_tick() < limit {
        let hz = step.sys_clk_hz();
        while step.current_tick() < limit && step.sys_clk_hz() == hz {
            assert!(step.step_one());
        }
        (&mut timed as &mut dyn BoardSystem).run_until_clock_change(limit);
        assert_eq!(timed.current_tick(), step.current_tick());
        assert_eq!(timed.sys_clk_hz(), step.sys_clk_hz());
        assert!(timed.save_state().unwrap() == step.save_state().unwrap());
    }
    assert_eq!(step.sys_clk_hz(), 400_000_000);
    full.run_until(limit);
    assert!(full.save_state().unwrap() == step.save_state().unwrap());
}

#[test]
fn timed_cable_after_pll_switch() {
    use essiun_wave::{
        input::{Action, At, EthernetInput, InputEvent},
        replay::InputSchedule,
        session::{Session, SessionOptions},
    };
    let Some(mut reference) = boot("clock400") else {
        return;
    };
    let mut ps = 0;
    let target = 100_000_000;
    let mut boards = [reference.fork().unwrap(), reference.fork().unwrap()];
    while ps < target {
        let hz = reference.sys_clk_hz();
        let before = reference.current_tick().0;
        assert!(reference.step_one());
        ps += (reference.current_tick().0 - before) * 1_000_000_000_000 / hz;
    }
    assert_eq!(reference.sys_clk_hz(), 400_000_000);
    for (b, step_mode) in boards.iter_mut().zip([false, true]) {
        let mut s = Session::new(SessionOptions { step_mode });
        let event = InputEvent {
            at: At::Fs(u128::from(target) * 1000),
            action: Action::Ethernet(EthernetInput::Cable(true)),
        };
        s.set_schedule(InputSchedule::new(vec![vec![event]], b.sys_clk_hz(), &|_| None).unwrap());
        s.run_until(b, 50_000).unwrap();
        assert_eq!(
            s.applied_log().entries[0].applied_tick,
            reference.current_tick().0
        );
    }
}
