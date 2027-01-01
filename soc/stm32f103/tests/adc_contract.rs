//! RM0008 §11, reset HSI and ADCPRE=/2 unless specified.
mod common;
use mimop::{bus::BusAccessor, state::SaveState, time::Tick};
use mimop_stm32f103::{bus::Stm32f103Bus as Bus, memory_map::*};
const A: u32 = 0x40012400;
const B: u32 = A + 0x400;
const SW: u32 = 0x5e0001;
const JSW: u32 = 0x20f001;
fn write(b: &mut Bus, a: u32, v: u32) {
    b.write32(&(), a, v).unwrap()
}
fn read(b: &mut Bus, a: u32) -> u32 {
    b.read32(&(), a).unwrap()
}
fn setup(b: &mut Bus) {
    write(b, RCC_BASE + 24, 0x60c);
    write(b, GPIOA_BASE, 0);
    b.set_analog_input(0, Some(1650));
    b.set_analog_input(1, Some(3300));
}
#[test]
fn registers_gate_and_sample_aperture() {
    let mut b = Bus::new(None);
    assert_eq!(read(&mut b, A + 36), 0);
    setup(&mut b);
    for base in [A, B] {
        assert_eq!(read(&mut b, base + 36), 4095);
        write(&mut b, base + 16, !0);
        assert_eq!(read(&mut b, base + 16), 0x3fffffff);
        write(&mut b, base + 16, 0);
        write(&mut b, base + 8, 1);
        assert_eq!(b.next_event(), None);
        write(&mut b, base + 8, 0x801);
        assert_eq!(b.next_event(), None);
    }
    for base in [A, B] {
        write(&mut b, base + 8, 0x801);
    }
    b.set_now(Tick(2));
    b.set_analog_input(0, Some(1100));
    b.set_now(Tick(3));
    b.set_analog_input(0, Some(0));
    b.set_now(Tick(27));
    assert_eq!(read(&mut b, A), 16);
    b.set_now(Tick(28));
    for base in [A, B] {
        assert_eq!(read(&mut b, base), 18);
        assert_eq!(read(&mut b, base + 76), 1365 << 4);
        assert_eq!(read(&mut b, base), 16);
        write(&mut b, base, 0);
        assert_eq!(read(&mut b, base), 0);
    }
    write(&mut b, B + 8, 0x800100);
    assert_eq!(read(&mut b, B + 8), 0);
}
#[test]
fn calibration_and_conversion_restore() {
    let mut s = common::program(&[0xe7fe]);
    setup(s.bus_mut());
    for (start, command, duration) in [(0, 9, 166), (166, 5, 166), (332, SW, 28)] {
        s.cpu_write32(A + 8, command).unwrap();
        s.run_until(Tick(start + 10));
        let mut fork = s.fork().unwrap();
        assert_eq!(fork.bus().next_event(), Some(Tick(start + duration)));
        s.run_until(Tick(start + duration - 1));
        if command != SW {
            assert_eq!(s.cpu_read32(A + 8).unwrap(), command);
        }
        s.step_one();
        while fork.current_tick() < Tick(start + duration) {
            assert!(fork.step_one())
        }
        assert_eq!(s.save_state().unwrap(), fork.save_state().unwrap());
        assert_eq!(s.cpu_read32(A + 8).unwrap(), command & !0x40000c);
    }
    assert_eq!(s.cpu_read32(A + 76).unwrap(), 2048);
}
#[test]
fn circular_scan_pending_request_restore() {
    let mut s = common::program(&[0xe7fe]);
    let b = s.bus_mut();
    setup(b);
    write(b, A + 4, 256);
    write(b, A + 44, 1 << 20);
    write(b, A + 52, 32);
    write(b, A + 8, 1);
    write(b, A + 8, SW | 258);
    s.run_until(Tick(30));
    let mut f = s.fork().unwrap();
    for system in [&mut s, &mut f] {
        let b = system.bus_mut();
        for (a, v) in [
            (RCC_BASE + 20, 1),
            (DMA1_BASE + 16, A + 76),
            (DMA1_BASE + 20, SRAM_BASE),
            (DMA1_BASE + 12, 2),
            (DMA1_BASE + 8, 0x5a1),
        ] {
            write(b, a, v)
        }
        assert_eq!(read(b, SRAM_BASE), 2048);
        system.run_until(Tick(112));
        assert_eq!(system.peek(SRAM_BASE, 4), Some(0xfff0800));
        assert_eq!(system.cpu_read32(DMA1_BASE + 12).unwrap(), 2);
        assert_eq!(system.cpu_read32(A).unwrap() & 2, 0);
    }
    assert_eq!(s.save_state().unwrap(), f.save_state().unwrap());
}
#[test]
fn injected_preempts_and_restarts_interrupted_rank() {
    let mut b = Bus::new(None);
    setup(&mut b);
    write(&mut b, A + 4, 256 | 128 | 1 << 22 | 1 << 9 | 1);
    write(&mut b, A + 36, 3000);
    write(&mut b, A + 44, 1 << 20);
    write(&mut b, A + 52, 32);
    write(&mut b, A + 56, 1 << 20 | 1 << 15);
    write(&mut b, A + 20, 2050);
    write(&mut b, A + 8, 1);
    write(&mut b, A + 8, 1);
    b.set_now(Tick(36));
    assert_eq!(read(&mut b, A + 76), 2048);
    write(&mut b, A + 8, JSW);
    b.set_now(Tick(64));
    assert_eq!(read(&mut b, A) & 5, 0);
    b.set_now(Tick(92));
    assert_eq!(read(&mut b, A) & 5, 5);
    assert_eq!(read(&mut b, A + 60), 65534);
    assert_eq!(read(&mut b, A + 64), 4095);
    b.set_now(Tick(119));
    assert_eq!(read(&mut b, A + 76), 2048);
    b.set_now(Tick(120));
    assert_eq!(read(&mut b, A + 76), 4095);
}
#[test]
fn automatic_injection_watchdog_and_shared_irq() {
    for (base, enable) in [(A, 64), (B, 32), (B, 128)] {
        let mut s = common::program(&[0xe7fe]);
        let b = s.bus_mut();
        setup(b);
        write(b, base + 4, enable | 1 << 23 | 1 << 10);
        write(b, base + 40, 3000);
        write(b, base + 56, 1 << 15);
        write(b, base + 8, 1);
        write(b, base + 8, SW);
        s.run_until(Tick(57));
        assert_eq!(s.cpu_read32(base).unwrap() & 7, 7);
        assert_eq!(s.cpu_read32(base + 60).unwrap(), 4095);
        assert_ne!(s.cpu_read32(0xe000e200).unwrap() & (1 << 18), 0);
    }
}
#[test]
fn internal_unbonded_and_digital() {
    for (base, ch, ts, code) in [
        (A, 16, true, 1750),
        (A, 17, true, 1489),
        (A, 17, false, 0),
        (B, 16, true, 0),
        (B, 17, true, 0),
        (A, 10, false, 0),
        (B, 8, false, 0),
    ] {
        let mut b = Bus::new(None);
        setup(&mut b);
        b.set_analog_input(ch, Some(3300));
        write(&mut b, base + 52, ch.into());
        write(&mut b, base + 8, 1);
        write(&mut b, base + 8, SW | ((ts as u32) << 23));
        b.set_now(Tick(28));
        assert_eq!(read(&mut b, base + 76), code);
    }
}
#[test]
fn compare_repeats_without_clearing_ccif_and_exti_injects() {
    let mut b = Bus::new(None);
    setup(&mut b);
    write(&mut b, RCC_BASE + 28, 1);
    write(&mut b, TIM2_BASE + 44, 49);
    write(&mut b, TIM2_BASE + 56, 10);
    write(&mut b, TIM2_BASE + 24, 0x7000);
    write(&mut b, TIM2_BASE, 1);
    b.set_now(Tick(12));
    write(&mut b, A + 8, 0x16e001);
    b.set_now(Tick(87));
    assert_eq!(read(&mut b, A) & 2, 0);
    for t in [88, 138] {
        b.set_now(Tick(t));
        assert_eq!(read(&mut b, A) & 2, 2);
        assert_eq!(read(&mut b, A + 76), 2048);
    }
    write(&mut b, EXTI_BASE + 4, 1 << 15);
    write(&mut b, EXTI_BASE + 16, 1 << 15);
    b.set_now(Tick(166));
    assert_eq!(read(&mut b, A + 60), 2048);
}
#[test]
fn unsupported_modes_and_overclock() {
    for (o, v) in [
        (4, 10 << 16),
        (4, (1 << 11) | (1 << 12)),
        (4, (1 << 10) | (1 << 12)),
        (8, SW),
    ] {
        let mut s = common::program(&[0xe7fe]);
        let b = s.bus_mut();
        setup(b);
        if v == SW {
            write(b, FLASH_INTERFACE_BASE, 2);
            write(b, RCC_BASE + 4, 14 << 18 | 4 << 8 | 2);
            write(b, RCC_BASE, 1 << 24 | 1);
            assert_eq!(b.rcc().clocks().pclk2_hz, 64000000);
            write(b, A + 8, 1);
        }
        write(b, A + o, v);
        s.step_one();
        assert!(
            s.halt_reason().is_some_and(|r| r.contains("unsupported:")),
            "{v:x} {:?}",
            s.halt_reason()
        );
    }
}

#[test]
fn prescalers_sample_times_and_gate_pause() {
    for (pre, divider) in [2, 4, 6, 8].into_iter().enumerate() {
        for (smp, cycles) in [14, 20, 26, 41, 54, 68, 84, 252].into_iter().enumerate() {
            let mut b = Bus::new(None);
            setup(&mut b);
            write(&mut b, RCC_BASE + 4, (pre as u32) << 14 | 4 << 11);
            write(&mut b, GPIOB_BASE, 0);
            b.set_analog_input(9, Some(2200));
            write(&mut b, A + 52, 9);
            write(&mut b, A + 16, (smp as u32) << 27);
            write(&mut b, A + 8, 1);
            write(&mut b, A + 8, SW);
            b.set_now(Tick(1));
            write(&mut b, RCC_BASE + 24, 0);
            assert_eq!(b.next_event(), None);
            b.set_now(Tick(12));
            write(&mut b, RCC_BASE + 24, 0x60c);
            let end = 11 + cycles * 2 * divider;
            b.set_now(Tick(end - 1));
            assert_eq!(read(&mut b, A) & 2, 0);
            b.set_now(Tick(end));
            assert_eq!(read(&mut b, A + 76), 2730);
            write(&mut b, RCC_BASE + 12, 512);
            write(&mut b, RCC_BASE + 12, 0);
            assert_eq!(read(&mut b, A + 8), 0);
        }
    }
}

#[test]
fn exti11_pad_and_tim2_input_capture() {
    use mimop_stm32f103::gpio::PortId;
    let mut b = Bus::new(None);
    setup(&mut b);
    write(&mut b, GPIOA_BASE, 4);
    write(&mut b, EXTI_BASE + 4, 1 << 11);
    write(&mut b, EXTI_BASE + 8, 1 << 11);
    write(&mut b, RCC_BASE + 28, 1);
    write(&mut b, TIM2_BASE + 24, 1);
    write(&mut b, TIM2_BASE + 32, 1);
    write(&mut b, A + 52, 1);
    write(&mut b, A + 8, 0x1cb001);
    b.gpio_mut(PortId::A).set_external(11, Some(true));
    b.set_now(Tick(4));
    write(&mut b, A + 56, 1 << 15);
    b.gpio_mut(PortId::A).set_external(0, Some(true));
    assert_eq!(b.take_unsupported(), None);
    b.set_now(Tick(32));
    assert_eq!(read(&mut b, A + 60), 4095);
    b.set_now(Tick(60));
    assert_eq!(read(&mut b, A + 76), 4095);
}

#[test]
fn wfi_and_dr_acknowledgement_before_exception_return() {
    let mut stepped = common::program(&[0xbf30, 0xe7fe]);
    let b = stepped.bus_mut();
    // PM0056 §2.3: the handler must lower IRQ18 before exception return.
    // ldr r0, =ADC2_DR / ldr r5, [r0] / adds r4, #1 / bx lr
    b.load_flash(0x200, &[1, 0x48, 5, 0x68, 1, 0x34, 0x70, 0x47]);
    b.load_flash(0x208, &(B + 76).to_le_bytes());
    setup(b);
    write(b, B + 4, 32);
    write(b, B + 8, 1);
    write(b, B + 8, SW);
    stepped.cpu_write32(0xe000e100, 1 << 18).unwrap();
    let mut batched = stepped.fork().unwrap();
    for _ in 0..80 {
        assert!(stepped.step_one());
    }
    batched.run_until(Tick(80));
    let snapshot = stepped.snapshot();
    assert_eq!(snapshot.cpu.r[4], 1);
    assert_eq!(snapshot.cpu.r[5], 2048);
    assert_eq!(snapshot.scs.nvic_line[0] & (1 << 18), 0);
    assert_eq!(batched.snapshot(), snapshot);
}

#[test]
fn all_timer_cc_routes_and_tim8_remap() {
    for (injected, sel, timer, cc) in [
        (false, 0, TIM1_BASE, 1),
        (false, 1, TIM1_BASE, 2),
        (false, 2, TIM1_BASE, 3),
        (false, 3, TIM2_BASE, 2),
        (false, 5, TIM4_BASE, 4),
        (true, 1, TIM1_BASE, 4),
        (true, 3, TIM2_BASE, 1),
        (true, 4, TIM3_BASE, 4),
    ] {
        let mut b = Bus::new(None);
        setup(&mut b);
        write(&mut b, RCC_BASE + 24, 0xe0d);
        write(&mut b, RCC_BASE + 28, 7);
        let trigger = if injected {
            0x8000 | sel << 12
        } else {
            0x100000 | sel << 17
        };
        write(&mut b, B + 8, trigger | 1);
        // CCxG forces a capture pulse only on an input channel.
        write(
            &mut b,
            timer + 24 + 4 * ((cc - 1) / 2),
            1 << (((cc - 1) % 2) * 8),
        );
        write(&mut b, timer + 20, 1 << cc);
        b.set_now(Tick(28));
        assert_eq!(read(&mut b, B + if injected { 60 } else { 76 }), 2048);
    }
    let mut b = Bus::new(None);
    setup(&mut b);
    write(&mut b, RCC_BASE + 24, 0x60d);
    write(&mut b, A + 8, 0x1c0001);
    write(&mut b, AFIO_BASE + 4, 1 << 18);
    assert!(b.take_unsupported().unwrap().starts_with("unsupported:"));
}

#[test]
fn calibration_commands_cannot_overlap() {
    let mut b = Bus::new(None);
    setup(&mut b);
    write(&mut b, A + 8, 9);
    b.set_now(Tick(20));
    write(&mut b, A + 8, 5);
    assert!(
        b.take_unsupported()
            .is_some_and(|r| r.starts_with("unsupported:"))
    );
}

#[test]
fn single_regular_rank_with_discen_stops_after_one_trigger() {
    // RM0008 §11.3: a single non-scanning rank exhausts the group on every trigger.
    let mut b = Bus::new(None);
    setup(&mut b);
    write(&mut b, A + 4, 1 << 11);
    write(&mut b, A + 8, 1);
    write(&mut b, A + 8, SW);
    assert_eq!(b.take_unsupported(), None);
    b.set_now(Tick(28));
    assert_eq!(read(&mut b, A + 76), 2048);
    assert_eq!(b.next_event(), None);
    write(&mut b, A + 8, 3);
    assert!(b.take_unsupported().unwrap().contains("discontinuous"));
}

// RM0008 §11.3.10. A short final subgroup never borrows ranks from the next scan.
#[test]
fn discontinuous_regular_subgroups_restore_and_restart() {
    let mut seed = 0xa341316cu32;
    for count in 1..=8 {
        let mut s = common::program(&[0xe7fe]);
        let b = s.bus_mut();
        setup(b);
        write(b, A + 4, 256 | 1 << 11 | (count - 1) << 13);
        write(b, A + 44, 8 << 20);
        write(b, A + 52, 32 | 1 << 15 | 1 << 25);
        write(b, A + 48, 32);
        write(b, A + 8, 1);
        assert_eq!(b.take_unsupported(), None);
        let mut start = 0;
        for first in (0..9).step_by(count as usize).chain([0]) {
            s.cpu_write32(A + 8, SW).unwrap();
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            s.run_until(Tick(start + 1 + u64::from(seed % 26)));
            let mut slow = s.fork().unwrap();
            for rank in first..(first + count).min(9) {
                start += 28;
                s.run_until(Tick(start));
                while slow.current_tick() < Tick(start) {
                    assert!(slow.step_one());
                }
                for sys in [&mut s, &mut slow] {
                    assert_eq!(sys.cpu_read32(A).unwrap() & 2, 2);
                    assert_eq!(
                        sys.cpu_read32(A + 76).unwrap(),
                        if rank % 2 == 0 { 2048 } else { 4095 }
                    );
                }
            }
            assert_eq!(s.bus().next_event(), None);
            assert_eq!(s.save_state().unwrap(), slow.save_state().unwrap());
        }
    }
}

// RM0008 §11.3.10. JEOC and EOC occur only on the last injected rank.
#[test]
fn injected_discontinuous_advances_one_rank_per_trigger() {
    let mut b = Bus::new(None);
    setup(&mut b);
    write(&mut b, B + 4, 256 | 1 << 12);
    write(&mut b, B + 56, 1 << 20 | 1 << 15);
    write(&mut b, B + 8, 1);
    assert_eq!(b.take_unsupported(), None);
    for i in 1..=4 {
        write(&mut b, B + 8, JSW);
        b.set_now(Tick(28 * i));
        assert_eq!(b.next_event(), None);
        assert_eq!(read(&mut b, B) & 6, if i % 2 == 0 { 6 } else { 0 });
        assert_eq!(read(&mut b, B + 60), 2048);
        if i % 2 == 0 {
            assert_eq!(read(&mut b, B + 64), 4095);
        }
        write(&mut b, B, 0);
    }
}

// RM0008 §11.10. The internal multiplexer still requires TSVREFE.
#[test]
fn configurable_sensor_voltage() {
    let mut b = Bus::new(None);
    setup(&mut b);
    b.set_analog_input(250, Some(1650));
    write(&mut b, A + 52, 16);
    write(&mut b, A + 8, 1);
    write(&mut b, A + 8, SW | 1 << 23);
    b.set_now(Tick(28));
    assert_eq!(read(&mut b, A + 76), 2048);
}

// RM0008 §§11.9.2–4. ADC2 starts first in the two interleaved modes.
#[test]
fn paired_regular_apertures_and_packed_data() {
    for (mode, delay) in [(6, 0), (7, 14), (8, 28)] {
        let mut b = Bus::new(None);
        setup(&mut b);
        write(&mut b, A + 4, mode << 16);
        write(&mut b, B + 52, 1);
        write(&mut b, B + 8, SW & !(1 << 22));
        write(&mut b, A + 8, 1);
        write(&mut b, A + 8, SW);
        b.set_now(Tick(28));
        assert_eq!(read(&mut b, B + 76), 4095);
        if delay > 0 {
            assert_eq!(read(&mut b, A) & 2, 0);
        }
        b.set_now(Tick(28 + delay));
        assert_eq!(read(&mut b, A + 76), 0x0fff0800);
        if mode == 8 {
            b.set_analog_input(1, Some(0));
            b.set_now(Tick(112));
            assert_eq!(read(&mut b, A + 76), 2048);
        }
    }
}

// RM0008 §§11.9.1, 11.9.5. Alternation is at injected sequence boundaries.
#[test]
fn paired_injected_routing() {
    for mode in [5, 9] {
        let mut b = Bus::new(None);
        setup(&mut b);
        write(&mut b, A + 4, mode << 16);
        write(&mut b, B + 56, 1 << 15);
        write(&mut b, B + 8, JSW & !(1 << 21));
        write(&mut b, A + 8, 1);
        write(&mut b, A + 8, JSW);
        b.set_now(Tick(28));
        assert_eq!(read(&mut b, A + 60), 2048);
        assert_eq!(read(&mut b, B + 60), if mode == 5 { 4095 } else { 0 });
        write(&mut b, A + 8, JSW);
        b.set_now(Tick(56));
        assert_eq!(read(&mut b, B + 60), 4095);
    }
}

// RM0008 §11.7 Table 68. TIM1/2/4 TRGO drive either injected group.
#[test]
fn injected_timer_updates() {
    for base in [A, B] {
        for (sel, timer) in [(0, TIM1_BASE), (2, TIM2_BASE), (5, TIM4_BASE)] {
            let mut b = Bus::new(None);
            setup(&mut b);
            write(&mut b, RCC_BASE + 24, 0xe0d);
            write(&mut b, RCC_BASE + 28, 7);
            write(&mut b, base + 8, 0x8001 | sel << 12);
            write(&mut b, timer + 4, 2 << 4);
            write(&mut b, timer + 20, 1);
            b.set_now(Tick(27));
            assert_eq!(read(&mut b, base + 60), 0);
            b.set_now(Tick(28));
            assert_eq!(read(&mut b, base + 60), 2048);
        }
    }
}

// RM0008 §11.3.3: the conversion in progress is reset and the new group starts.
#[test]
fn a_changed_sequence_restarts_its_group() {
    let mut b = Bus::new(None);
    setup(&mut b);
    write(&mut b, A + 4, 256);
    write(&mut b, A + 44, 1 << 20);
    write(&mut b, A + 8, 1);
    write(&mut b, A + 8, SW);
    b.set_now(Tick(38));
    write(&mut b, A + 52, 1);
    b.set_now(Tick(65));
    assert_eq!(read(&mut b, A + 76), 2048);
    b.set_now(Tick(66));
    assert_eq!(read(&mut b, A + 76), 4095);
    write(&mut b, A + 8, JSW);
    b.set_now(Tick(70));
    write(&mut b, A + 56, 1 << 15);
    // The interrupted regular group starts again after the injected one.
    write(&mut b, A + 52, 0);
    b.set_now(Tick(97));
    assert_eq!(read(&mut b, A) & 4, 0);
    b.set_now(Tick(98));
    assert_eq!(read(&mut b, A) & 4, 4);
    assert_eq!(read(&mut b, A + 60), 4095);
    b.set_now(Tick(126));
    assert_eq!(read(&mut b, A + 76), 2048);
    assert_eq!(b.take_unsupported(), None);
}
