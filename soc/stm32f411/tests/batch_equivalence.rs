use essiun_core::{bus::BusAccessor, time::Tick};
use essiun_stm32f411::{memory_map as m, system::Stm32f411System};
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

fn compare(mut reference: Stm32f411System, mut batched: Stm32f411System, splits: &[u64]) {
    for &end in splits {
        while reference.current_tick().0 < end {
            assert!(reference.step_one());
        }
        batched.run_until(Tick(end));
        assert_eq!(reference.snapshot(), batched.snapshot(), "at tick {end}");
        assert_eq!(reference.cpu(), batched.cpu(), "at tick {end}");
    }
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
fn gpio_input_changes_between_slices_match_steps() {
    use essiun_stm32f411::gpio::PortId;
    let mut a = poll(m::GPIOA_BASE + 0x10);
    let mut b = poll(m::GPIOA_BASE + 0x10);
    for sys in [&mut a, &mut b] {
        sys.bus_mut().write32(&(), m::RCC_BASE + 0x30, 1).unwrap();
    }
    for end in [17, 55, 101] {
        while a.current_tick().0 < end {
            assert!(a.step_one());
        }
        b.run_until(Tick(end));
        assert_eq!(a.snapshot(), b.snapshot());
        for sys in [&mut a, &mut b] {
            sys.bus_mut()
                .gpio_mut(PortId::A)
                .set_external(0, Some(end != 55));
        }
    }
}

#[test]
fn usart_status_poll_and_rx_data_clear_match_steps() {
    use essiun_stm32f411::usart::{UsartId, bit, reg};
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
    use essiun_stm32f411::{gpio::PortId, usart::bit};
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
