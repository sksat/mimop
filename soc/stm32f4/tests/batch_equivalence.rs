use mimop::{
    bus::BusAccessor,
    state::{SaveState, StateCodec},
    time::Tick,
};
use mimop_stm32f4::{memory_map as m, system::Stm32f411System};
use proptest::prelude::*;

fn poll(address: u32) -> Stm32f411System {
    let mut sys = Stm32f411System::new(None);
    let mut image = [0xff; 12];
    image[0..4].copy_from_slice(&0x2002_0000u32.to_le_bytes());
    image[4..8].copy_from_slice(&0x0800_0009u32.to_le_bytes());
    image[8..10].copy_from_slice(&0x6808u16.to_le_bytes()); // ldr r0, [r1]
    image[10..12].copy_from_slice(&0xe7fdu16.to_le_bytes()); // b 0x08000008
    sys.bus_mut().load_flash(0, &image);
    sys.reset().unwrap();
    sys.cpu_mut().r[1] = address;
    sys
}

fn compare(
    reference: Stm32f411System,
    batched: Stm32f411System,
    splits: &[u64],
) -> Stm32f411System {
    compare_paths(reference, batched, splits).1
}

fn compare_paths(
    mut reference: Stm32f411System,
    mut batched: Stm32f411System,
    splits: &[u64],
) -> (Stm32f411System, Stm32f411System) {
    for &end in splits {
        while reference.current_tick().0 < end {
            assert!(reference.step_one());
        }
        batched.run_until(Tick(end));
        assert_eq!(reference.snapshot(), batched.snapshot(), "at tick {end}");
        assert_eq!(reference.cpu(), batched.cpu(), "at tick {end}");
        assert_eq!(
            reference.executed_instructions(),
            batched.executed_instructions(),
            "at tick {end}"
        );
        let state = |s: &Stm32f411System| {
            let mut s = s.fork().unwrap();
            // Fast-forwarding can leave lazy counters based at an earlier tick.
            for addr in [0xe000_e018, m::TIM2_BASE + 0x24] {
                let _ = s.cpu_read32(addr);
            }
            s.save_state_with(StateCodec::Postcard).unwrap()
        };
        assert!(state(&reference) == state(&batched), "state at tick {end}");
    }
    (reference, batched)
}

#[test]
fn tim_sr_and_cnt_reads_match_steps_across_deadlines() {
    // RM0383 §13.4: CNT advances on timer clocks and SR.UIF latches at update.
    // STM32F411 SVD TIM2: CR1 reset 0, ARR reset 0xffff_ffff; tests set both explicitly.
    for offset in [0x10, 0x24] {
        let mut a = poll(m::TIM2_BASE + offset);
        a.bus_mut().write32(&(), m::RCC_BASE + 0x40, 1).unwrap();
        a.bus_mut().write32(&(), m::TIM2_BASE + 0x2c, 31).unwrap();
        a.bus_mut().write32(&(), m::TIM2_BASE, 1).unwrap();
        let mut b = poll(m::TIM2_BASE + offset);
        b.bus_mut().write32(&(), m::RCC_BASE + 0x40, 1).unwrap();
        b.bus_mut().write32(&(), m::TIM2_BASE + 0x2c, 31).unwrap();
        b.bus_mut().write32(&(), m::TIM2_BASE, 1).unwrap();
        compare(a, b, &[1, 7, 31, 32, 33, 101, 1000]);
    }
}

#[test]
fn pure_mmio_poll_uses_long_batches() {
    let mut sys = poll(m::TIM2_BASE + 0x10);
    sys.bus_mut().write32(&(), m::RCC_BASE + 0x40, 1).unwrap();
    sys.bus_mut()
        .write32(&(), m::TIM2_BASE + 0x2c, 0xffff)
        .unwrap();
    sys.bus_mut().write32(&(), m::TIM2_BASE, 1).unwrap();
    sys.run_until(Tick(100_000));
    assert!(sys.batch_exits() < 100, "{} exits", sys.batch_exits());
    // RM0383 §13.4.5: SR flags latch regardless of DIER; the poll lap can
    // skip only until the first flag-setting timer clock.
    assert!(
        sys.poll_ff_ticks() > 90_000,
        "{} skipped",
        sys.poll_ff_ticks()
    );
    assert!(sys.batched_ticks() >= sys.poll_ff_ticks());
}

#[test]
fn two_mem_nonprovable_lap_backs_off_proofs() {
    // RM0383 §13.4.5: TIM2_SR is pollable, but the accumulating register
    // prevents the lap from returning to its initial CPU state.
    let mut sys = poll(m::TIM2_BASE + 0x10);
    let mut image = [0xff; 16];
    image[0..4].copy_from_slice(&0x2002_0000u32.to_le_bytes());
    image[4..8].copy_from_slice(&0x0800_0009u32.to_le_bytes());
    image[8..10].copy_from_slice(&0x6808u16.to_le_bytes());
    image[10..12].copy_from_slice(&0x681au16.to_le_bytes());
    image[12..14].copy_from_slice(&0x3401u16.to_le_bytes());
    image[14..16].copy_from_slice(&0xe7fbu16.to_le_bytes());
    sys.bus_mut().load_flash(0, &image);
    sys.reset().unwrap();
    sys.cpu_mut().r[1] = m::TIM2_BASE + 0x10;
    sys.cpu_mut().r[3] = m::SRAM_BASE;
    sys.bus_mut().write32(&(), m::RCC_BASE + 0x40, 1).unwrap();
    sys.run_until(Tick(10_000));
    assert_eq!(sys.poll_ff_ticks(), 0);
    // Capped exponential backoff: ~7 failures reach the 64-lap cap, then at
    // most one proof per 65 laps of this 4-instruction loop.
    assert!(
        sys.poll_proof_attempts() <= 8 + 10_000 / 4 / 65,
        "{} attempts",
        sys.poll_proof_attempts()
    );
}

#[test]
fn two_pollable_reads_do_not_end_every_lap() {
    let mut sys = poll(m::TIM2_BASE + 0x10);
    let mut image = [0xff; 14];
    image[0..4].copy_from_slice(&0x2002_0000u32.to_le_bytes());
    image[4..8].copy_from_slice(&0x0800_0009u32.to_le_bytes());
    image[8..10].copy_from_slice(&0x6808u16.to_le_bytes()); // ldr r0, [r1]
    image[10..12].copy_from_slice(&0x681au16.to_le_bytes()); // ldr r2, [r3]
    image[12..14].copy_from_slice(&0xe7fcu16.to_le_bytes()); // b 0x08000008
    sys.bus_mut().load_flash(0, &image);
    sys.reset().unwrap();
    sys.cpu_mut().r[1] = m::TIM2_BASE + 0x10;
    sys.cpu_mut().r[3] = m::TIM2_BASE + 0x24;
    sys.bus_mut().write32(&(), m::RCC_BASE + 0x40, 1).unwrap();
    sys.run_until(Tick(10_000));
    assert_eq!(sys.poll_ff_ticks(), 0);
    // ~3333 three-instruction laps: a batch per lap would be thousands; the
    // capped backoff keeps it to a few per 16 laps during the ramp.
    assert!(
        sys.batch_exits() < 10_000 / 3 / 16,
        "{} batches",
        sys.batch_exits()
    );
}

#[test]
fn pure_polling_sources_skip_most_laps() {
    // RM0383 §§8.4, 9.5, 10.1, 13.4, 19.6: these values have no event
    // within the 100k-tick phase except the infrequent SysTick wrap.
    for address in [
        m::TIM2_BASE + 0x24,
        m::USART2_BASE,
        m::GPIOA_BASE + 0x10,
        m::DMA1_BASE,
        0xe000_e010,
    ] {
        let mut sys = poll(address);
        sys.bus_mut().write32(&(), m::RCC_BASE + 0x30, 1).unwrap();
        sys.bus_mut()
            .write32(&(), m::RCC_BASE + 0x40, (1 << 17) | 1)
            .unwrap();
        if address == m::TIM2_BASE + 0x24 {
            sys.bus_mut()
                .write32(&(), m::TIM2_BASE + 0x2c, 0xffff)
                .unwrap();
            sys.bus_mut()
                .write32(&(), m::TIM2_BASE + 0x28, 1023)
                .unwrap();
            sys.bus_mut().write32(&(), m::TIM2_BASE + 0x14, 1).unwrap();
            sys.bus_mut().write32(&(), m::TIM2_BASE, 1).unwrap();
        }
        if address == 0xe000_e010 {
            sys.cpu_write32(0xe000_e014, 0xffff).unwrap();
            sys.cpu_write32(0xe000_e010, 5).unwrap();
        }
        sys.run_until(Tick(100_000));
        assert!(
            sys.poll_ff_ticks() > 90_000,
            "{address:#x}: {}",
            sys.poll_ff_ticks()
        );
    }
}

#[test]
fn long_polling_phases_match_reference_and_skip() {
    // RM0383 §§8.4, 9.5, 10.1, 13.4, 19.6: compare both sides of
    // prescaled CNT and COUNTFLAG transitions with the instruction reference.
    for address in [
        m::TIM2_BASE + 0x10,
        m::TIM2_BASE + 0x24,
        m::GPIOA_BASE + 0x10,
        m::DMA1_BASE,
        0xe000_e010,
    ] {
        let make = || {
            let mut sys = poll(address);
            sys.bus_mut().write32(&(), m::RCC_BASE + 0x30, 1).unwrap();
            sys.bus_mut().write32(&(), m::RCC_BASE + 0x40, 1).unwrap();
            if (m::TIM2_BASE..m::TIM2_BASE + 0x400).contains(&address) {
                let sr = address == m::TIM2_BASE + 0x10;
                sys.bus_mut()
                    .write32(&(), m::TIM2_BASE + 0x2c, if sr { 31 } else { 0xffff })
                    .unwrap();
                sys.bus_mut()
                    .write32(&(), m::TIM2_BASE + 0x28, if sr { 0 } else { 1023 })
                    .unwrap();
                sys.bus_mut().write32(&(), m::TIM2_BASE + 0x14, 1).unwrap();
                sys.bus_mut().write32(&(), m::TIM2_BASE, 1).unwrap();
            }
            if address == 0xe000_e010 {
                sys.cpu_write32(0xe000_e014, 4095).unwrap();
                sys.cpu_write32(0xe000_e010, 5).unwrap();
            }
            sys
        };
        let batched = compare(
            make(),
            make(),
            &[
                1, 16, 31, 32, 33, 1023, 1024, 4095, 4096, 4100, 65_535, 65_536, 65_537, 100_000,
            ],
        );
        assert!(
            batched.poll_ff_ticks() > 90_000,
            "{address:#x}: {}",
            batched.poll_ff_ticks()
        );
    }
}

#[test]
fn dma_m2m_rewrites_sram_poll_code_between_slices() {
    // RM0383 §9.3.6: DMA2 M2M can overwrite executable SRAM. The next
    // run_until slice must fetch the new halfword and abandon the old lap.
    let make = || {
        let mut sys = poll(m::GPIOA_BASE + 0x10);
        sys.bus_mut().load_sram(0, &[0x08, 0x68, 0xfd, 0xe7]);
        sys.bus_mut().load_sram(100, &[0xfe, 0xe7]);
        sys.cpu_mut().set_pc(m::SRAM_BASE);
        sys
    };
    let mut reference = make();
    let mut batched = make();
    while reference.current_tick().0 < 1000 {
        assert!(reference.step_one());
    }
    batched.run_until(Tick(1000));
    assert_eq!(reference.snapshot(), batched.snapshot());
    assert!(
        batched.poll_ff_ticks() > 900,
        "{} skipped, {} attempts, {} batches",
        batched.poll_ff_ticks(),
        batched.poll_proof_attempts(),
        batched.batch_exits()
    );
    let skipped_before = batched.poll_ff_ticks();
    for sys in [&mut reference, &mut batched] {
        sys.bus_mut()
            .write32(&(), m::RCC_BASE + 0x30, 1 << 22)
            .unwrap();
        let stream = m::DMA2_BASE + 0x10;
        sys.bus_mut().write32(&(), stream + 4, 2).unwrap();
        sys.bus_mut()
            .write32(&(), stream + 8, m::SRAM_BASE + 100)
            .unwrap();
        sys.bus_mut()
            .write32(&(), stream + 12, m::SRAM_BASE)
            .unwrap();
        sys.bus_mut()
            .write32(&(), stream, 2 << 6 | 1 << 9 | 1 << 10 | 1)
            .unwrap();
    }
    while reference.current_tick().0 < 2000 {
        assert!(reference.step_one());
    }
    batched.run_until(Tick(2000));
    assert_eq!(reference.snapshot(), batched.snapshot());
    assert_eq!(batched.poll_ff_ticks(), skipped_before);
}

#[test]
fn dma_tx_status_poll_matches_frames_and_skips() {
    use mimop_stm32f4::gpio::PortId;
    // RM0383 §§9.3.16, 19.6: DMA stream EN and TCIF change only when a
    // USART TX request is serviced; the pending serial event bounds each lap.
    let stream = m::DMA1_BASE + 0x10 + 6 * 0x18;
    for address in [m::DMA1_BASE + 4, stream] {
        let make = || {
            let mut sys = poll(address);
            sys.bus_mut()
                .write32(&(), m::RCC_BASE + 0x30, (1 << 21) | 1)
                .unwrap();
            sys.bus_mut()
                .write32(&(), m::RCC_BASE + 0x40, 1 << 17)
                .unwrap();
            sys.bus_mut().write32(&(), m::GPIOA_BASE, 2 << 4).unwrap();
            sys.bus_mut()
                .write32(&(), m::GPIOA_BASE + 0x20, 7 << 8)
                .unwrap();
            sys.bus_mut().write32(&(), m::USART2_BASE + 8, 10).unwrap();
            sys.bus_mut()
                .write32(&(), m::USART2_BASE + 12, (1 << 13) | (1 << 3))
                .unwrap();
            sys.bus_mut()
                .write32(&(), m::USART2_BASE + 20, 1 << 7)
                .unwrap();
            sys.bus_mut().load_sram(0, b"AB");
            sys.bus_mut().write32(&(), stream + 4, 2).unwrap();
            sys.bus_mut()
                .write32(&(), stream + 8, m::USART2_BASE + 4)
                .unwrap();
            sys.bus_mut()
                .write32(&(), stream + 12, m::SRAM_BASE)
                .unwrap();
            sys.bus_mut()
                .write32(&(), stream, 4 << 25 | 1 << 6 | 1 << 10 | 1)
                .unwrap();
            sys
        };
        let mut reference = make();
        let mut batched = make();
        for end in [1, 99, 100, 101, 200, 201, 1000, 100_000] {
            while reference.current_tick().0 < end {
                assert!(reference.step_one());
            }
            batched.run_until(Tick(end));
            assert_eq!(
                reference.snapshot(),
                batched.snapshot(),
                "{address:#x} tick {end}"
            );
            assert_eq!(
                reference.bus_mut().take_tx_on_pin(PortId::A, 2),
                batched.bus_mut().take_tx_on_pin(PortId::A, 2)
            );
        }
        assert!(
            batched.poll_ff_ticks() > 90_000,
            "{address:#x}: {}",
            batched.poll_ff_ticks()
        );
    }
}

#[test]
fn usart_sr_poll_during_tx_matches_frames_and_skips() {
    use mimop_stm32f4::gpio::PortId;
    // RM0383 §19.6.1: TXE/TC change at the queued byte's start and end;
    // the serial event deadline bounds a proof of the status-read lap.
    let make = || {
        let mut sys = poll(m::USART2_BASE);
        sys.bus_mut().write32(&(), m::RCC_BASE + 0x30, 1).unwrap();
        sys.bus_mut()
            .write32(&(), m::RCC_BASE + 0x40, 1 << 17)
            .unwrap();
        sys.bus_mut().write32(&(), m::GPIOA_BASE, 2 << 4).unwrap();
        sys.bus_mut()
            .write32(&(), m::GPIOA_BASE + 0x20, 7 << 8)
            .unwrap();
        sys.bus_mut()
            .write32(&(), m::USART2_BASE + 8, 1000)
            .unwrap();
        sys.bus_mut()
            .write32(&(), m::USART2_BASE + 12, (1 << 13) | (1 << 3))
            .unwrap();
        sys.bus_mut()
            .write32(&(), m::USART2_BASE + 4, b'A' as u32)
            .unwrap();
        sys
    };
    let mut reference = make();
    let mut batched = make();
    for end in [1, 9999, 10_000, 10_001, 19_999, 20_000, 30_000] {
        while reference.current_tick().0 < end {
            assert!(reference.step_one());
        }
        batched.run_until(Tick(end));
        assert_eq!(reference.snapshot(), batched.snapshot(), "tick {end}");
        assert_eq!(
            reference.executed_instructions(),
            batched.executed_instructions()
        );
        assert_eq!(
            reference.bus_mut().take_tx_on_pin(PortId::A, 2),
            batched.bus_mut().take_tx_on_pin(PortId::A, 2)
        );
    }
    assert!(batched.poll_ff_ticks() > 27_000);
}

#[test]
fn side_effecting_and_multi_read_laps_do_not_fast_forward() {
    // RM0383 §19.6.2: DR consumes RXNE; a proof must reject the read even
    // when the byte and flags happen to be unchanged on this particular lap.
    for address in [m::USART2_BASE + 4, m::TIM2_BASE + 0x14] {
        let mut a = poll(address);
        let mut b = poll(address);
        for sys in [&mut a, &mut b] {
            sys.bus_mut()
                .write32(&(), m::RCC_BASE + 0x40, (1 << 17) | 1)
                .unwrap();
        }
        compare(a, b, &[10, 100, 1000]);
        let mut sys = poll(address);
        sys.bus_mut()
            .write32(&(), m::RCC_BASE + 0x40, (1 << 17) | 1)
            .unwrap();
        sys.run_until(Tick(1000));
        assert_eq!(sys.poll_ff_ticks(), 0);
    }

    // RM0383 §13.4: SR and CNT are individually pollable, but a lap
    // reading both cannot be represented by one value. A store remains
    // forbidden even when it writes identical bytes (RM0383 §2.2.2).
    // IT is visible state even when it clears at the end (DDI 0403E A7.7).
    for (code, r2) in [
        (&[0x08, 0x68, 0x48, 0x69, 0xfc, 0xe7][..], None),
        (
            &[0x08, 0x68, 0x10, 0x60, 0xfc, 0xe7][..],
            Some(m::SRAM_BASE),
        ),
        (&[0x00, 0x20, 0x08, 0xbf, 0x08, 0x68, 0xfb, 0xe7][..], None),
    ] {
        let make = || {
            let mut sys = poll(m::TIM2_BASE + 0x10);
            sys.bus_mut().load_flash(8, code);
            sys.reset().unwrap();
            sys.cpu_mut().r[1] = m::TIM2_BASE + 0x10;
            if let Some(value) = r2 {
                sys.cpu_mut().r[2] = value;
            }
            sys.bus_mut().write32(&(), m::RCC_BASE + 0x40, 1).unwrap();
            sys
        };
        let sys = compare(make(), make(), &[1, 17, 100, 1000]);
        assert_eq!(sys.poll_ff_ticks(), 0);
        assert!(!sys.is_halted());
    }
}

#[test]
fn systick_countflag_and_nvic_reads_match_steps() {
    // RM0383 §10.1: CSR reads clear COUNTFLAG, but leave the next
    // SysTick deadline and pending exception unchanged.
    for address in [0xe000_e010, 0xe000_e018, 0xe000_e100] {
        let mut a = poll(address);
        let mut b = poll(address);
        for sys in [&mut a, &mut b] {
            sys.cpu_write32(0xe000_e014, 7).unwrap();
            sys.cpu_write32(0xe000_e010, 5).unwrap();
        }
        compare(a, b, &[1, 7, 8, 9, 31, 100, 1000]);
    }
}

#[test]
fn systick_tickint_handler_interrupts_proven_poll_laps() {
    // RM0383 §10.1: TICKINT pends SysTick on the wrap even though the
    // foreground loop only reads CSR while COUNTFLAG is zero.
    let make = || {
        let mut sys = Stm32f411System::new(None);
        let mut image = [0xff; 0x44];
        image[..4].copy_from_slice(&0x2002_0000u32.to_le_bytes());
        image[4..8].copy_from_slice(&0x0800_0009u32.to_le_bytes());
        image[8..10].copy_from_slice(&0x6808u16.to_le_bytes());
        image[10..12].copy_from_slice(&0xe7fdu16.to_le_bytes());
        image[60..64].copy_from_slice(&0x0800_0041u32.to_le_bytes());
        image[64..66].copy_from_slice(&0x4770u16.to_le_bytes());
        sys.bus_mut().load_flash(0, &image);
        sys.reset().unwrap();
        sys.cpu_mut().r[1] = 0xe000_e010;
        sys.cpu_write32(0xe000_e014, 4095).unwrap();
        sys.cpu_write32(0xe000_e010, 7).unwrap();
        sys
    };
    let batched = compare(make(), make(), &[1, 4095, 4096, 4097, 8192, 20_000]);
    assert!(batched.poll_ff_ticks() > 18_000);
}

#[test]
fn tim_uie_handler_interrupts_proven_poll_laps() {
    // RM0383 §13.4.5: the DIER.UIE event must end the batch at the UIF
    // transition, before the IRQ handler clears SR and resumes polling.
    let make = || {
        let mut sys = Stm32f411System::new(None);
        let mut image = [0xff; 0x104];
        image[..4].copy_from_slice(&0x2002_0000u32.to_le_bytes());
        image[4..8].copy_from_slice(&0x0800_0009u32.to_le_bytes());
        image[8..10].copy_from_slice(&0x6818u16.to_le_bytes()); // ldr r0,[r3]
        image[10..12].copy_from_slice(&0xe7fdu16.to_le_bytes());
        image[176..180].copy_from_slice(&0x0800_0101u32.to_le_bytes());
        image[256..258].copy_from_slice(&0x601au16.to_le_bytes()); // str r2,[r3]
        image[258..260].copy_from_slice(&0x4770u16.to_le_bytes());
        sys.bus_mut().load_flash(0, &image);
        sys.reset().unwrap();
        sys.cpu_mut().r[3] = m::TIM2_BASE + 0x10;
        sys.cpu_mut().r[2] = 0;
        sys.bus_mut().write32(&(), m::RCC_BASE + 0x40, 1).unwrap();
        sys.bus_mut()
            .write32(&(), m::TIM2_BASE + 0x2c, 4095)
            .unwrap();
        sys.bus_mut().write32(&(), m::TIM2_BASE + 0x0c, 1).unwrap();
        sys.bus_mut().write32(&(), m::TIM2_BASE, 1).unwrap();
        sys.cpu_write32(0xe000_e100, 1 << 28).unwrap();
        sys
    };
    let batched = compare(make(), make(), &[1, 4095, 4096, 4097, 8192, 20_000]);
    assert!(batched.poll_ff_ticks() > 18_000);
}

#[test]
fn gpio_input_changes_between_slices_match_steps() {
    use mimop_stm32f4::gpio::PortId;
    let mut a = poll(m::GPIOA_BASE + 0x10);
    let mut b = poll(m::GPIOA_BASE + 0x10);
    for sys in [&mut a, &mut b] {
        sys.bus_mut().write32(&(), m::RCC_BASE + 0x30, 1).unwrap();
    }
    for end in [17, 55, 101, 10_000, 20_000, 30_000] {
        while a.current_tick().0 < end {
            assert!(a.step_one());
        }
        b.run_until(Tick(end));
        assert_eq!(a.snapshot(), b.snapshot());
        assert_eq!(a.executed_instructions(), b.executed_instructions());
        for sys in [&mut a, &mut b] {
            sys.bus_mut()
                .gpio_mut(PortId::A)
                .set_external(0, Some(end != 55));
        }
    }
    assert!(b.poll_ff_ticks() > 27_000);
}

#[test]
fn usart_status_poll_and_rx_data_clear_match_steps() {
    use mimop_stm32f4::usart::{UsartId, bit, reg};
    // RM0383 §19.6.1–2: reading DR clears RXNE; RXNEIE exposes that
    // change to the USART IRQ line at the instruction boundary.
    // STM32F411 SVD USART2: SR reset 0x00c0_0000 (documented bit-position
    // typo; TXE/TC are bits 7/6), CR1 reset 0, BRR reset 0.
    for offset in [reg::SR, reg::DR] {
        let mut a = poll(m::USART2_BASE + offset);
        let mut b = poll(m::USART2_BASE + offset);
        for sys in [&mut a, &mut b] {
            sys.bus_mut()
                .write32(&(), m::RCC_BASE + 0x40, 1 << 17)
                .unwrap();
            sys.bus_mut()
                .write32(&(), m::USART2_BASE + reg::BRR, 1)
                .unwrap();
            sys.bus_mut()
                .write32(
                    &(),
                    m::USART2_BASE + reg::CR1,
                    bit::CR1_UE | bit::CR1_RE | bit::CR1_RXNEIE,
                )
                .unwrap();
            assert!(
                sys.bus_mut()
                    .usart_mut(UsartId::Two)
                    .push_rx(b'Z' as u16, Tick(2))
            );
        }
        compare(a, b, &[1, 2, 10, 20, 100]);
    }
}

#[test]
fn tim_sr_poll_clear_and_gpio_toggle_match_edges() {
    // RM0383 §13.4.5: UIF latches at overflow even with DIER.UIE clear;
    // software clears the rc_w0 SR bit by writing zero.
    let make = || {
        let mut sys = poll(m::TIM2_BASE + 0x10);
        let words: [u16; 8] = [
            0x6908, // ldr r0, [r1, #16] (SR)
            0x4210, // tst r0, r2
            0xd0fc, // beq first ldr
            0x2000, // movs r0, #0
            0x6108, // str r0, [r1, #16]
            0x6958, // ldr r0, [r3, #20] (ODR)
            0x4050, // eors r0, r2
            0x6158, // str r0, [r3, #20]
        ];
        let mut code = Vec::new();
        for word in words {
            code.extend_from_slice(&word.to_le_bytes());
        }
        code.extend_from_slice(&0xe7f6u16.to_le_bytes()); // b first ldr
        sys.bus_mut().load_flash(8, &code);
        sys.cpu_mut().r[1] = m::TIM2_BASE;
        sys.cpu_mut().r[2] = 1;
        sys.cpu_mut().r[3] = m::GPIOA_BASE;
        sys.bus_mut().write32(&(), m::RCC_BASE + 0x30, 1).unwrap();
        sys.bus_mut().write32(&(), m::RCC_BASE + 0x40, 1).unwrap();
        sys.bus_mut().write32(&(), m::GPIOA_BASE, 1).unwrap();
        sys.bus_mut().write32(&(), m::TIM2_BASE + 0x2c, 15).unwrap();
        sys.bus_mut().write32(&(), m::TIM2_BASE, 1).unwrap();
        sys.bus_mut().set_pad_edge_recording(true);
        sys
    };
    let mut a = make();
    let mut b = make();
    for end in [1, 15, 16, 17, 50, 100, 500] {
        while a.current_tick().0 < end {
            assert!(a.step_one());
        }
        b.run_until(Tick(end));
        assert_eq!(a.snapshot(), b.snapshot(), "tick {end}");
        assert_eq!(a.bus_mut().take_pad_edges(), b.bus_mut().take_pad_edges());
    }
}

#[test]
fn usart_txe_poll_sends_string_with_identical_frames() {
    use mimop_stm32f4::{gpio::PortId, usart::bit};
    // RM0383 §19.6.1–2: TXE permits the next DR write while a frame is active.
    let make = || {
        let mut sys = poll(m::USART2_BASE);
        let words: [u16; 10] = [
            0x6808, // ldr r0, [r1] (SR)
            0x4210, // tst r0, r2 (TXE)
            0xd0fc, // beq first ldr
            0x7818, // ldrb r0, [r3]
            0x2800, // cmp r0, #0
            0xd002, // beq end
            0x6048, // str r0, [r1, #4] (DR)
            0x3301, // adds r3, #1
            0xe7f6, // b first ldr
            0xe7fe, // end: b end
        ];
        let mut code = Vec::new();
        for word in words {
            code.extend_from_slice(&word.to_le_bytes());
        }
        sys.bus_mut().load_flash(8, &code);
        sys.bus_mut().load_sram(0, b"OK\0");
        sys.cpu_mut().r[1] = m::USART2_BASE;
        sys.cpu_mut().r[2] = bit::SR_TXE;
        sys.cpu_mut().r[3] = m::SRAM_BASE;
        sys.bus_mut().write32(&(), m::RCC_BASE + 0x30, 1).unwrap();
        sys.bus_mut()
            .write32(&(), m::RCC_BASE + 0x40, 1 << 17)
            .unwrap();
        sys.bus_mut().write32(&(), m::GPIOA_BASE, 2 << 4).unwrap();
        sys.bus_mut()
            .write32(&(), m::GPIOA_BASE + 0x20, 7 << 8)
            .unwrap();
        sys.bus_mut().write32(&(), m::USART2_BASE + 8, 1).unwrap();
        sys.bus_mut()
            .write32(&(), m::USART2_BASE + 12, bit::CR1_UE | bit::CR1_TE)
            .unwrap();
        sys
    };
    let mut a = make();
    let mut b = make();
    let mut frames = Vec::new();
    for end in [1, 9, 10, 11, 20, 40, 100, 250] {
        while a.current_tick().0 < end {
            assert!(a.step_one());
        }
        b.run_until(Tick(end));
        assert_eq!(a.snapshot(), b.snapshot(), "tick {end}");
        let expected = a.bus_mut().take_tx_on_pin(PortId::A, 2);
        assert_eq!(expected, b.bus_mut().take_tx_on_pin(PortId::A, 2));
        frames.extend(expected.into_iter().map(|frame| frame.data as u8));
    }
    assert_eq!(frames, b"OK");
}

proptest! {
    #[test]
    fn random_poll_splits_match_steps(points in prop::collection::vec(1u64..600, 1..20)) {
        let mut points = points;
        points.sort_unstable();
        points.dedup();
        points.push(600);
        compare(poll(m::GPIOA_BASE + 0x10), poll(m::GPIOA_BASE + 0x10), &points);
    }
}

#[test]
fn spi_poll_matches_steps_at_txe_rxne_and_overrun() {
    let setup = || {
        let mut sys = poll(0x4001_3008);
        for (a, v) in [
            (m::RCC_BASE + 68, 4096),
            (0x4001_3000, 0x37c),
            (0x4001_300c, 1),
            (0x4001_300c, 2),
        ] {
            sys.cpu_write32(a, v).unwrap();
        }
        sys
    };
    let mut sys = compare(
        setup(),
        setup(),
        &[1, 2047, 2048, 2049, 4095, 4096, 4097, 4100],
    );
    assert!(sys.poll_ff_ticks() > 3000);
    assert_eq!(sys.cpu().r[0] & 0x43, 0x43);
    sys.cpu_read32(0x4001_300c).unwrap();
    sys.run_until(Tick(4200));
    assert_eq!(sys.cpu().r[0] & 0x43, 2);
}

#[test]
fn cache_alias_and_patch_with_systick_match_steps() {
    use mimop_cortex_m::v7m::decode_cache::ENTRIES;
    const SRAM: u32 = m::SRAM_BASE;
    const PATCH: usize = 5_000;
    // The two B.W encodings share a slot. The far branch must skip one extra halfword.
    let mut code = vec![0x3301u16; PATCH];
    code[..2].copy_from_slice(&[0xf000, 0xb800]);
    // ADDS r4,#1 becomes ADDS r4,#2 after the first visit.
    code.extend([0x3401, 0x8011, 0x4730]);
    code.resize(ENTRIES, 0xde00);
    code.extend([0xf000, 0xb801, 0xde00, 0x3701, 0x4700]);

    let mut sys = Stm32f411System::new(None);
    let bytes: Vec<_> = code.iter().flat_map(|op| op.to_le_bytes()).collect();
    sys.bus_mut().load_sram(0, &bytes);
    sys.cpu_mut().set_pc(SRAM);
    sys.cpu_mut().set_sp_main(SRAM + m::SRAM_SIZE);
    sys.cpu_mut().r[..3].copy_from_slice(&[SRAM | 1, 0x3402, SRAM + 2 * PATCH as u32]);
    sys.cpu_mut().r[6] = (SRAM + 2 * ENTRIES as u32) | 1;
    sys.bus_mut().load_flash(60, &0x0800_0041u32.to_le_bytes());
    sys.bus_mut().load_flash(64, &[1, 0x35, 0x70, 0x47]); // SysTick counts in r5
    sys.cpu_write32(0xe000_e014, 4095).unwrap();
    sys.cpu_write32(0xe000_e010, 7).unwrap();

    let (steps, batch) = compare_paths(sys.fork().unwrap(), sys, &[4095, 4096, 16_000]);
    assert!(steps.save_state().unwrap() == batch.save_state().unwrap());
    assert!(batch.batched_ticks() > 15_000);
    assert_eq!(batch.cpu().r[4], 5);
    assert_eq!(batch.cpu().r[5], 3);
    assert_eq!(batch.cpu().r[7], 3);
}

proptest! {
 #![proptest_config(ProptestConfig::with_cases(12))]
 // RM0383 §20.3. RXNE and OVR appear at successive external frame boundaries.
 #[test]
 fn external_spi_restore(hz in 250000u32..2000000,word in 0u16..256,split in 1u64..50){
    let spi=0x40013000;
    let mut a=poll(spi+8);
    for (addr,v) in [(m::RCC_BASE+68,4096),(spi,0x240),(spi+12,0x36)]{
        a.bus_mut().write32(&(),addr,v).unwrap();
    }
    a.bus_mut().spi_transfer(mimop::board_io::SpiTransfer{bus:1,hz,words:vec![word,1]},16000000).unwrap();
    a.run_until(Tick(split));
    let mut b=poll(spi+8);
    b.restore_state(&a.save_state().unwrap()).unwrap();
    let mut done=compare(a,b,&[60,129,300,1028]);
    assert_eq!(done.bus_mut().take_spi_result().unwrap().words,vec![Some(0x36),None]);
    assert_eq!(done.bus_mut().read32(&(),spi+12).unwrap(),u32::from(word));
 }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(16))]
    // RM0383 §19.3 synchronous mode, §19.6.1 TXE and TC.
    #[test]
    fn synchronous_poll_boundaries(word in 0..512u32, flags in 0..8u32, split in 180..345u64) {
        let mut sys = poll(m::USART2_BASE);
        sys.bus_mut().write32(&(), m::RCC_BASE + 0x40, 1 << 17).unwrap();
        for (offset, value) in [(8, 16), (16, 0x800 | flags << 8), (12, 0x3008), (4, word)] {
            sys.bus_mut().write32(&(), m::USART2_BASE + offset, value).unwrap();
        }
        let other = sys.fork().unwrap();
        compare(sys, other, &[split, 360, 400]);
    }
}

// RM0383 §19.3 and §19.6. A Thumb program writes CR2, CR3, CR1 and DR, then polls SR.
#[test]
fn firmware_selects_wire_modes() {
    use mimop_stm32f4::{
        gpio::PortId,
        usart::{UsartId, WireEvent, bit::*},
    };
    for (b, c) in [
        (0, CR3_HDSEL),
        (0, CR3_RTSE | CR3_CTSE),
        (CR2_LINEN, 0),
        (CR2_CLKEN | CR2_LBCL, 0),
    ] {
        let mut sys = poll(m::USART2_BASE);
        let mut code = Vec::new();
        for insn in [0x610au16, 0x614b, 0x60cc, 0x604d, 0x6808, 0xe7fd] {
            code.extend(insn.to_le_bytes());
        }
        sys.bus_mut().load_flash(8, &code);
        sys.reset().unwrap();
        sys.cpu_mut().r[1..6].copy_from_slice(&[
            m::USART2_BASE,
            b,
            c,
            CR1_TE | CR1_RE | CR1_UE | u32::from(b == CR2_LINEN),
            0x5a,
        ]);
        for (a, v) in [
            (m::RCC_BASE + 0x30, 1),
            (m::RCC_BASE + 0x40, 1 << 17),
            (m::GPIOA_BASE, 0x2a),
            (m::GPIOA_BASE + 32, 0x777),
            (m::USART2_BASE + 8, 16),
        ] {
            sys.bus_mut().write32(&(), a, v).unwrap();
        }
        sys.bus_mut()
            .gpio_mut(PortId::A)
            .set_external(0, Some(true));
        sys.bus_mut().usart_mut(UsartId::Two).observe_wire();
        sys.run_until(Tick(400));
        if c & CR3_CTSE != 0 {
            assert_eq!(sys.cpu().r[0] & SR_TXE, 0);
            sys.bus_mut()
                .gpio_mut(PortId::A)
                .set_external(0, Some(false));
        }
        sys.run_until(Tick(650));
        let status = sys.cpu().r[0];
        assert_ne!(status & SR_TC, 0);
        let events = sys.bus_mut().usart_mut(UsartId::Two).take_wire_events();
        if b == CR2_LINEN {
            assert!(
                events
                    .iter()
                    .any(|e| matches!(e, WireEvent::Break { low: 208, .. }))
            );
        }
        if b & CR2_CLKEN != 0 {
            assert_eq!(
                events
                    .iter()
                    .filter(|e| matches!(e, WireEvent::Ck(..)))
                    .count(),
                16
            );
        }
        if c & CR3_CTSE != 0 {
            assert_ne!(status & SR_CTS, 0);
        }
        if c == CR3_HDSEL {
            assert_ne!(status & SR_RXNE, 0);
        }
    }
}
