mod common;
use common::*;
use mimop_core::{state::SaveState, time::Tick};
use mimop_stm32h743::usart::UsartId::Usart3;

#[test]
fn arithmetic_poll_tx_and_sleep_irq() {
    for case in 0..3 {
        let s = match case {
            0 => program(&[0x3001, 0xe7fd]),
            1 => {
                // TDR write followed by a TC poll on ISR bit 6.
                let mut s = program(&[0x60c1, 0x6802, 0x0652, 0xd5fc, 0xe7fa]);
                serial(&mut s, 9);
                s.cpu_mut().r[..2].copy_from_slice(&[U + 28, 65]);
                s
            }
            _ => {
                let mut s = program(&[0xbf30, 0x2301, 0xe7fe]);
                serial(&mut s, 37);
                s.cpu_write32(0xe000e104, 128).unwrap();
                s.cpu_mut().r[..2].copy_from_slice(&[U + 36, 0x24000000]);
                s.bus_mut()
                    .load_flash(0x200, &[2, 0x68, 10, 0x60, 0x70, 0x47]);
                assert!(s.bus_mut().usart_mut(Usart3).push_rx(42, Tick(19)));
                s
            }
        };
        let mut reference = s.fork().unwrap();
        for _ in 0..5000 {
            assert!(reference.step_one());
        }
        let expected = reference.save_state().unwrap();
        for chunk in [7, 317, 5000] {
            let mut b = s.fork().unwrap();
            while b.current_tick() < Tick(5000) {
                b.run_until(Tick((b.current_tick().0 + chunk).min(5000)));
                assert!(!b.is_halted(), "{:?}", b.halt_reason());
            }
            assert_eq!(b.snapshot(), reference.snapshot());
            assert!(
                b.save_state().unwrap() == expected,
                "case {case}, chunk {chunk}"
            );
            if chunk == 5000 {
                match case {
                    0 => assert_eq!(b.cpu().r[0], 2500),
                    1 => {
                        assert!(b.poll_ff_ticks() > 3000);
                        // TE starts with an idle frame. TC polling adds a gap after each byte.
                        assert_eq!(
                            b.take_tx(Usart3).iter().map(|f| f.data).collect::<Vec<_>>(),
                            [65; 3]
                        );
                    }
                    _ => {
                        assert!(b.sleep_ff_ticks() > 900);
                        assert_eq!(b.peek(0x24000000, 4), Some(42));
                        assert_eq!(b.cpu().r[3], 1);
                    }
                }
            }
        }
    }
}

#[path = "common/eth.rs"]
mod ethernet;
use ethernet::*;
use mimop_stm32_common::ip::eth::reg::*;
use mimop_stm32h743::system::Stm32h743System as System;

fn check_poll(s: &System, ticks: u64, minimum: u64) {
    let mut reference = s.fork().unwrap();
    let end = Tick(s.current_tick().0 + ticks);
    while reference.current_tick() < end {
        assert!(reference.step_one());
    }
    let expected = reference.save_state().unwrap();
    for chunk in [317, ticks] {
        let mut run = s.fork().unwrap();
        while run.current_tick() < end {
            run.run_until(Tick((run.current_tick().0 + chunk).min(end.0)));
            assert!(!run.is_halted());
        }
        if chunk == ticks {
            assert!(run.poll_ff_ticks() >= minimum, "{}", run.poll_ff_ticks());
        }
        assert_eq!(run.snapshot(), reference.snapshot());
        assert!(run.save_state().unwrap() == expected);
    }
}

#[test]
fn mdio_busy_poll() {
    for attached in [false, true] {
        let mut s = program(&[0x6802, 0x07d2, 0xd4fc, 0xe7fe]);
        if attached {
            connected(s.bus_mut());
        } else {
            w(s.bus_mut(), EN, 1 << 15);
        }
        w(s.bus_mut(), E + MACMDIOAR, ID);
        s.cpu_mut().r[0] = E + MACMDIOAR;
        check_poll(&s, 10000, 3000);
    }
}

#[test]
fn software_reset_poll() {
    let mut s = program(&[0x6802, 0x07d2, 0xd4fc, 0xe7fe]);
    connected(s.bus_mut());
    af(s.bus_mut(), PADS.ref_clk, false);
    w(s.bus_mut(), E + DMAMR, 1);
    s.cpu_mut().r[0] = E + DMAMR;
    check_poll(&s, 5000, 3000);
    s.run_until(Tick(5000));
    assert_eq!(s.snapshot().eth.dmamr, 1);
    af(s.bus_mut(), PADS.ref_clk, true);
    check_poll(&s, 500, 0);
    s.run_until(Tick(5500));
    assert_eq!(s.snapshot().eth.dmamr, 0);
}

#[test]
fn dma_status_poll() {
    for tx in [true, false] {
        // TPS bit 14 distinguishes reading from suspended. RPS bit 8 marks an active receiver.
        let (shift, branch) = if tx { (17, 0xd5fc) } else { (23, 0xd4fc) };
        let mut s = program(&[0xe7fe, 0x6802, 0x12 | shift << 6, branch, 0xe7fe]);
        connected(s.bus_mut());
        s.run_until(Tick(LINK));
        s.cpu_mut().set_pc(0x08000102);
        s.cpu_mut().r[0] = E + DMADSR;
        start(s.bus_mut(), tx, RAM + 512);
        if !tx {
            s.bus_mut().push_ethernet_frame(vec![3; 60]).unwrap();
        }
        check_poll(&s, 1000, if tx { 100 } else { 0 });
    }
}

#[test]
fn clock_changes_end_batches() {
    for mpu in [false, true] {
        // Consecutive stores to D1CFGR halve and restore the CPU clock.
        let mut step = program(&[0x6001, 0x6002, 0xe7fe]);
        step.cpu_mut().r[..3].copy_from_slice(&[R + 24, 8 << 8, 0]);
        if mpu {
            step.cpu_write32(0xe000_ed94, 5).unwrap();
        }
        let mut run = step.fork().unwrap();
        let mut full = step.fork().unwrap();
        for (tick, hz) in [(1, 32_000_000), (2, 64_000_000), (100, 64_000_000)] {
            while step.current_tick() < Tick(tick) {
                assert!(step.step_one());
            }
            run.run_until_clock_change(Tick(100));
            assert_eq!((run.current_tick(), run.sys_clk_hz()), (Tick(tick), hz));
            assert!(step.save_state().unwrap() == run.save_state().unwrap());
        }
        full.run_until(Tick(100));
        assert!(step.save_state().unwrap() == full.save_state().unwrap());
    }
}

#[test]
fn pending_system_reset_changes_clock_on_first_step() {
    let mut step = program(&[0xe7fe]);
    step.cpu_write32(R + 24, 8 << 8).unwrap();
    step.cpu_write32(0xe000_ed0c, 0x05fa_0004).unwrap();
    let mut run = step.fork().unwrap();
    assert!(step.step_one());
    run.run_until_clock_change(Tick(100));
    assert_eq!(
        (run.current_tick(), run.sys_clk_hz()),
        (Tick(1), 64_000_000)
    );
    assert!(run.save_state().unwrap() == step.save_state().unwrap());
}

#[test]
fn flash_poll_and_store_boundaries() {
    let mut s = program(&[0x6802, 0x07d2, 0xd4fc, 0xe7fe]);
    s.cpu_mut().r[0] = F + 0x110;
    for (o, v) in [(4, 0x45670123), (4, 0xcdef89ab), (12, 0x32)] {
        s.cpu_write32(F + 256 + o, v).unwrap();
    }
    for i in 0..8 {
        s.cpu_write32(0x08100000 + 4 * i, 0).unwrap();
    }
    check_poll(&s, 6500, 5000);
    let mut s = program(&[0x6008, 0xe7fe]);
    s.cpu_mut().r[1] = 0x08000800;
    check_poll(&s, 8, 0);
}

#[test]
fn poll_branch_in_last_flash_halfword() {
    let mut s = program(&[]);
    // LDR r1, [r0] followed by a branch back to the load.
    s.bus_mut().load_flash(0x1f_fffc, &[0x01, 0x68, 0xfd, 0xe7]);
    s.cpu_mut().set_pc(0x081f_fffc);
    s.cpu_mut().r[0] = 0x5802_4400;
    check_poll(&s, 500, 400);
}

#[test]
fn adc_store_timer_dma_and_sleep() {
    let a = 0x40022000;
    // STR starts the conversion inside a batch. EOS wakes WFI even after DMA pops DR.
    let mut s = program(&[0xe7fe, 0x2200, 0x3201, 0x6001, 0xbf30, 0x2301, 0xe7fe]);
    s.set_adc_pad(mimop_stm32h743::adc::Pad::Pa0C, Some(1650))
        .unwrap();
    let on = 1 << 28 | 3 << 8;
    for (reg, v) in [
        (R + 0xd8, 33),
        (R + 0xe8, 1),
        (a + 0x308, 1 << 16),
        (a + 8, on),
        (a + 28, 1),
        (a + 12, 1 << 31 | 1 << 13 | 11 << 5 | 1 << 10 | 3),
        (a + 4, 8),
        (0xe000e100, 1 << 18),
        (0x40020800, 9),
        (0x40020014, 4),
        (0x40020018, a + 64),
        (0x4002001c, 0x24000000),
        (0x40020010, 0x5501),
        (0x40000004, 2 << 4),
        (0x4000002c, 99),
        (0x40000014, 1),
    ] {
        s.cpu_write32(reg, v).unwrap();
    }
    s.run_until(Tick(640));
    s.cpu_write32(a + 8, on | 1).unwrap();
    s.run_until(Tick(660));
    s.cpu_write32(0x40000000, 1).unwrap();
    s.cpu_mut().set_pc(0x08000102);
    s.cpu_mut().r[..2].copy_from_slice(&[a + 8, on | 5]);
    // Clear EOS in the handler.
    s.bus_mut().load_flash(0x200, &[0x2c, 0x60, 0x70, 0x47]);
    s.cpu_mut().r[4] = 8;
    s.cpu_mut().r[5] = a;
    check_poll(&s, 1000, 0);
    s.run_until(Tick(1660));
    assert_eq!(s.cpu().r[3], 1);
    assert_eq!(s.peek(0x2400000c, 4), Some(32768));
}

#[test]
fn calibration_poll_stops_when_adcal_clears() {
    for code in [
        &[0x6888, 0x2800, 0xd4fc, 0xe7fe][..],
        &[0xf8da, 8, 0x2800, 0xd4fb, 0xe7fe],
    ] {
        let mut s = program(&[0xe7fe]);
        for (a, v) in [
            (R + 0xd8, 32),
            (0x40022308, 1 << 16),
            (0x40022008, 0x10000300),
        ] {
            s.cpu_write32(a, v).unwrap();
        }
        s.run_until(Tick(640));
        s.cpu_write32(0x40022008, 0x90000300).unwrap();
        for (i, hw) in code.iter().enumerate() {
            s.bus_mut()
                .load_flash(0x110 + i * 2, &u16::to_le_bytes(*hw));
        }
        s.cpu_mut().set_pc(0x08000110);
        s.cpu_mut().r[1] = 0x40022000;
        s.cpu_mut().r[10] = 0x40022000;
        let due = s.bus().next_event().unwrap();
        check_poll(&s, due.0 - 640 + 10, 100);
    }
}

#[test]
fn mpu_calibration_and_watchdog_laps() {
    let mut s = program(&[0x6888, 0x2800, 0xd4fc, 0xe7fe]);
    for (a, v) in [
        (R + 0xd8, 32),
        (0x40022308, 1 << 16),
        (0x40022008, 0x10000300),
        (0xe000_ed94, 5),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s.run_until(Tick(640));
    s.cpu_mut().set_pc(0x08000100);
    s.cpu_mut().r[1] = 0x40022000;
    s.cpu_write32(0x40022008, 0x90000300).unwrap();
    check_poll(&s, 1001, 850);
    check_poll(&s, 3000, 1800);
    for changing in [false, true] {
        // cpsid i, push {r2}, str r1,[r0], pop {r2}, cpsie i, nop/adds, branch
        let mut s = program(&[
            0xb672,
            0xb404,
            0x6001,
            0xbc04,
            0xb662,
            if changing { 0x3201 } else { 0xbf00 },
            0xe7f8,
        ]);
        s.cpu_mut().r[0] = 0x58004800;
        s.cpu_mut().r[1] = 0xaaaa;
        s.cpu_write32(0xe000_ed94, 5).unwrap();
        check_poll(&s, 8000, if changing { 0 } else { 7000 });
        s.cpu_write32(0x58004800, 0xcccc).unwrap();
        check_poll(&s, 25000, if changing { 0 } else { 24000 });
    }
}

#[test]
fn reload_loop_with_a_ram_counter_cannot_skip_writes() {
    // The registers repeat at the reload, but [r2] is incremented each lap.
    let mut s = program(&[0x6001, 0x6813, 0x3301, 0x6013, 0x2300, 0xe7f9]);
    s.cpu_mut().r[0] = 0x58004800;
    s.cpu_mut().r[1] = 0xaaaa;
    s.cpu_mut().r[2] = 0x24000000;
    check_poll(&s, 1500, 0);
    s.run_until(Tick(1500));
    assert_eq!(s.poll_ff_ticks(), 0);
    assert_eq!(s.peek(0x24000000, 4), Some(250));
}

#[test]
fn mpu_iwdg_update_poll_ends_at_sync_edge() {
    let mut s = program(&[0x68c8, 0x2800, 0xd1fc, 0xe7fe]);
    s.cpu_mut().r[1] = 0x58004800;
    for (a, v) in [
        (0xe000_ed94, 5),
        (0x58004800, 0xcccc),
        (0x58004800, 0x5555),
        (0x58004810, 2500),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    check_poll(&s, 4001, 3500);
    check_poll(&s, 16000, 8000);
}
