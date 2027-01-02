use mimop::assert_dsl::MemWidth;
use mimop::bus::BusAccessor;
use mimop_atmega328p::system::Atmega328pSystem;
use mimop_atmega328p::{
    adc::AvrAdc,
    analog_comparator::AvrAnalogComparator,
    eeprom::AvrEeprom,
    spi::AvrSpi,
    timer::{Timer8, Timer16, TimerBase},
    twi::{AvrTwi, EmptyBus},
    usart::AvrUsart,
    watchdog::AvrWatchdog,
};
use proptest::prelude::*;

const DIR: &str = env!("CARGO_MANIFEST_DIR");

fn word(sys: &mut Atmega328pSystem, pc: usize, opcode: u16) {
    sys.flash[pc * 2..pc * 2 + 2].copy_from_slice(&opcode.to_le_bytes());
}

fn irq_loop(vector: u32) -> Atmega328pSystem {
    let mut sys = Atmega328pSystem::new();
    sys.cpu.sp = 0x08ff;
    word(&mut sys, 0, 0x9478); // SEI
    word(&mut sys, 1, 0xcfff); // RJMP -1
    word(&mut sys, vector as usize * 2, 0x9543); // INC r20
    word(&mut sys, vector as usize * 2 + 1, 0x9518); // RETI
    sys
}

fn compare_varied_slices(
    mut reference: Atmega328pSystem,
    mut batched: Atmega328pSystem,
    slices: &[u64],
    mut before_slice: impl FnMut(usize, &mut Atmega328pSystem, &mut Atmega328pSystem),
) -> (Atmega328pSystem, usize) {
    let mut limit = 0;
    let mut steps = 0;
    for (i, &size) in slices.iter().enumerate() {
        before_slice(i, &mut reference, &mut batched);
        limit += size;
        while reference.current_tick.0 < limit && !reference.is_halted() {
            if reference.step_one_reference().is_none() {
                break;
            }
            steps += 1;
        }
        batched.run_until(mimop::time::Tick(limit));
        assert_eq!(
            reference.debug_state_fingerprint(),
            batched.debug_state_fingerprint(),
            "slice {i}"
        );
        assert_eq!(reference.halt_reason(), batched.halt_reason(), "slice {i}");
        assert_eq!(reference.usart0.drain_tx(), batched.usart0.drain_tx());
        for addr in 0..0x100 {
            assert_eq!(
                reference.read_memory_u64(addr, MemWidth::U8),
                batched.read_memory_u64(addr, MemWidth::U8),
                "slice {i} addr {addr:#x}"
            );
        }
    }
    (batched, steps)
}

#[test]
fn cpu_windows_cover_timer_busy_loops() {
    let mut timer0 = irq_loop(mimop_atmega328p::timer::TIMER0_OVF_VECT);
    timer0.timer0.tccrb = 3; // prescaler 64
    timer0.timer0.timsk = 1;
    let mut timer0_ref = irq_loop(mimop_atmega328p::timer::TIMER0_OVF_VECT);
    timer0_ref.timer0.tccrb = 3;
    timer0_ref.timer0.timsk = 1;
    let slices = [7, 300, 16_000, 3, 1000, 16_000, 16_000, 16_000];
    let (result, steps) = compare_varied_slices(timer0_ref, timer0, &slices, |_, _, _| {});
    assert!(result.cpu.r[20] > 0);
    assert!(
        result.window_insns() * 10 >= steps as u64 * 9,
        "{} / {steps}",
        result.window_insns()
    );

    let mut timer1 = irq_loop(mimop_atmega328p::timer::TIMER1_COMPA_VECT);
    timer1.timer1.tccrb = 0x09; // CTC, prescaler 1
    timer1.timer1.ocra = 1999;
    timer1.timer1.timsk = 2;
    let mut timer1_ref = irq_loop(mimop_atmega328p::timer::TIMER1_COMPA_VECT);
    timer1_ref.timer1.tccrb = 0x09;
    timer1_ref.timer1.ocra = 1999;
    timer1_ref.timer1.timsk = 2;
    let (result, steps) = compare_varied_slices(timer1_ref, timer1, &slices, |_, _, _| {});
    assert!(result.cpu.r[20] > 0);
    assert!(
        result.window_insns() * 10 >= steps as u64 * 9,
        "{} / {steps}",
        result.window_insns()
    );
}

#[test]
fn platformio_cpu_windows_cover_busy_firmware() {
    for name in ["timer1_ctc", "compute_bench"] {
        let Some(hex) = mimop_testkit::firmware::build_pio_hex(DIR, name) else {
            continue;
        };
        let image = mimop::hex::parse(std::str::from_utf8(&hex).unwrap()).unwrap();
        let mut a = Atmega328pSystem::new();
        let mut b = Atmega328pSystem::new();
        for block in &image.blocks {
            a.load_flash(block.address as usize, &block.bytes);
            b.load_flash(block.address as usize, &block.bytes);
        }
        let slices = [
            7, 300, 16_000, 3, 1000, 16_000, 16_000, 16_000, 16_000, 16_000, 16_000, 16_000, 16_000,
        ];
        let (result, steps) = compare_varied_slices(a, b, &slices, |_, _, _| {});
        assert!(
            result.window_insns() * 10 >= steps as u64 * 9,
            "{name}: {} / {steps}",
            result.window_insns()
        );
    }
}

#[test]
fn adc_conversion_windows_and_completion_boundaries() {
    for free_running in [false, true] {
        for irq in [false, true] {
            for limit in [49, 50, 51, 75, 76, 77, 200, 1000] {
                let mut a = irq_loop(mimop_atmega328p::adc::ADC_VECT);
                let mut b = irq_loop(mimop_atmega328p::adc::ADC_VECT);
                for sys in [&mut a, &mut b] {
                    sys.adc.set_channel_raw(0, 0x2ab);
                    sys.adc.io_write(
                        0x7a,
                        0xc0 | if free_running { 0x20 } else { 0 } | if irq { 8 } else { 0 },
                    );
                }
                let (result, _) = compare_varied_slices(a, b, &[7, limit - 7], |_, _, _| {});
                assert!(result.window_insns() > 0);
                if limit >= 51 {
                    assert_eq!(result.adc.io_read_raw(0x78), Some(0xab));
                    assert_eq!(result.adc.io_read_raw(0x79), Some(2));
                    assert_eq!(result.adc.is_converting(), free_running);
                    if !irq {
                        assert_ne!(result.adc.io_read_raw(0x7a).unwrap() & 0x10, 0);
                    }
                }
            }
        }
    }
}

#[test]
fn noninterrupting_completions_do_not_end_windows() {
    // With NOPs and no MMIO, a masked completion must cost no window instructions.
    for adc in [false, true] {
        let mut idle = Atmega328pSystem::new();
        let mut active = Atmega328pSystem::new();
        let mut reference = Atmega328pSystem::new();
        for sys in [&mut idle, &mut active, &mut reference] {
            sys.load_flash(0, &[0; 2048]);
        }
        for sys in [&mut active, &mut reference] {
            if adc {
                sys.adc.io_write(0x7a, 0xe0); // free running, no ADIE
            } else {
                sys.usart0.io_write(0xc1, 0x10);
                sys.usart0.io_write(0xc4, 0);
                for byte in 0..4 {
                    assert_eq!(
                        sys.usart0.inject_rx_after_frame(byte),
                        mimop_atmega328p::usart::RxEnqueue::Accepted
                    );
                }
            }
        }
        idle.run_until(mimop::time::Tick(1000));
        let (active, _) = compare_varied_slices(reference, active, &[1000], |_, _, _| {});
        assert_eq!(active.window_insns(), idle.window_insns());
    }
}

#[test]
fn queued_rx_interrupt_and_mmio_boundaries() {
    for irq in [false, true] {
        for limit in [159, 160, 161, 318, 319, 320, 600] {
            let mut a = irq_loop(18);
            let mut b = irq_loop(18);
            for sys in [&mut a, &mut b] {
                // Read UDR0 in the ISR so subsequent queued frames can interrupt.
                word(sys, 37, 0x9100); // LDS r16, UDR0
                word(sys, 38, 0x00c6);
                word(sys, 39, 0x9518); // RETI
                sys.usart0.io_write(0xc1, 0x10 | if irq { 0x80 } else { 0 });
                sys.usart0.io_write(0xc4, 0);
                for byte in 0..4 {
                    assert_eq!(
                        sys.usart0.inject_rx_after_frame(byte),
                        mimop_atmega328p::usart::RxEnqueue::Accepted
                    );
                }
            }
            let (result, _) = compare_varied_slices(a, b, &[7, limit - 7, 1000], |_, _, _| {});
            assert_eq!(result.cpu.r[20] > 0, irq);
        }
    }
}

#[test]
fn adc_and_rx_mmio_flush_and_interrupt_enable() {
    let mut a = irq_loop(mimop_atmega328p::adc::ADC_VECT);
    let mut b = irq_loop(mimop_atmega328p::adc::ADC_VECT);
    for sys in [&mut a, &mut b] {
        sys.cpu.pc = 64;
        sys.cpu.sreg = 0x80;
        word(sys, 36, 0x9100); // RX ISR: LDS r16, UDR0; RETI
        word(sys, 37, 0x00c6);
        word(sys, 38, 0x9518);
        let mut pc = 64;
        for _ in 0..16 {
            word(sys, pc, 0);
            pc += 1;
        }
        for addr in [0x7a, 0x78, 0x79, 0xc0, 0xc1, 0xc6] {
            word(sys, pc, 0x9100); // LDS r16, addr
            word(sys, pc + 1, addr);
            pc += 2;
            word(sys, pc, 0x9300); // STS SRAM, r16
            word(sys, pc + 1, 0x100 + addr);
            pc += 2;
        }
        word(sys, pc, 0xc000 | (((64i32 - pc as i32 - 1) as u16) & 0xfff));
        sys.adc.io_write(0x7a, 0xe0);
        sys.usart0.io_write(0xc1, 0x10);
        sys.usart0.io_write(0xc4, 0);
    }
    let (result, _) = compare_varied_slices(
        a,
        b,
        &[49, 1, 1, 25, 1, 83, 1, 200, 1000, 7, 2000],
        |i, a, b| {
            for sys in [a, b] {
                sys.adc.set_channel_raw(0, (i * 91) as u16);
                sys.usart0.inject_rx_after_frame(i as u8);
                if i == 8 {
                    sys.adc.io_write(0x7a, 0xe8); // enable ADIE with ADIF already set
                    sys.usart0.io_write(0xc1, 0x90); // enable RXCIE after masked arrivals
                }
            }
        },
    );
    assert!(result.cpu.r[20] > 0);
    assert!(result.window_insns() > 100);
    assert!(result.window_io_accesses() > 0);
}

#[test]
fn adc_compute_runs_mostly_in_windows() {
    let Some(elf) = mimop_testkit::firmware::build_avr_asm(DIR, "adc_compute") else {
        return;
    };
    let mut a = Atmega328pSystem::new();
    let mut b = Atmega328pSystem::new();
    a.load_elf(&elf).unwrap();
    b.load_elf(&elf).unwrap();
    let (result, steps) =
        compare_varied_slices(a, b, &[7, 300, 3000, 1, 2, 16000, 31000], |i, a, b| {
            for sys in [a, b] {
                sys.adc.set_channel_raw(0, (i * 137) as u16);
            }
        });
    assert!(
        result.window_insns() * 10 > steps as u64 * 8,
        "{} / {steps}",
        result.window_insns()
    );
    let cycles = result.current_tick.0;
    assert!(
        result.window_io_accesses() * 100 > cycles * 3,
        "{} in-window accesses over {cycles} cycles",
        result.window_io_accesses()
    );
}

#[test]
fn adc_deadline_matches_reference_without_toolchain() {
    let mut a = irq_loop(mimop_atmega328p::adc::ADC_VECT);
    a.adc.io_write(0x7a, 0xcf); // ADEN, ADSC, ADIE, prescaler 128
    let mut b = irq_loop(mimop_atmega328p::adc::ADC_VECT);
    b.adc.io_write(0x7a, 0xcf);
    let (result, _) = compare_varied_slices(a, b, &[7, 300, 16000, 3, 1000], |_, _, _| {});
    assert!(result.cpu.r[20] > 0);
}

#[test]
fn analog_comparator_observation_matches_reference_without_toolchain() {
    let mut a = irq_loop(mimop_atmega328p::analog_comparator::ANALOG_COMP_VECT);
    let mut b = irq_loop(mimop_atmega328p::analog_comparator::ANALOG_COMP_VECT);
    for sys in [&mut a, &mut b] {
        sys.ac.set_ain0_mv(1000);
        sys.ac.set_ain1_mv(2000);
        sys.ac.io_write(0x50, 0x08); // toggle interrupt
    }
    let (result, _) = compare_varied_slices(a, b, &[7, 300, 16000, 3, 1000, 300], |i, a, b| {
        if i > 0 {
            let mv = if i & 1 == 0 { 1000 } else { 3000 };
            a.ac.set_ain0_mv(mv);
            b.ac.set_ain0_mv(mv);
        }
    });
    assert!(result.cpu.r[20] > 0);
}

#[test]
fn timer_event_at_window_edge_matches_reference_without_toolchain() {
    let mut a = Atmega328pSystem::new();
    a.cpu.sp = 0x08ff;
    word(&mut a, 0, 0x9478); // SEI
    for pc in 1..4 {
        word(&mut a, pc, 0);
    }
    word(&mut a, 4, 0x940e); // CALL word 10, four cycles
    word(&mut a, 5, 10);
    word(&mut a, 10, 0xcfff);
    word(&mut a, 32, 0x9543); // Timer0 overflow vector
    word(&mut a, 33, 0x9518);
    a.timer0.tccrb = 1;
    a.timer0.tcnt = 0xf8; // overflow on cycle 8
    a.timer0.timsk = 1;
    let mut b = Atmega328pSystem::new();
    b.cpu.sp = a.cpu.sp;
    b.flash.clone_from(&a.flash);
    b.timer0.tccrb = 1;
    b.timer0.tcnt = 0xf8;
    b.timer0.timsk = 1;
    let (result, _) = compare_varied_slices(a, b, &[8, 7, 300, 16000, 3, 1000], |_, _, _| {});
    assert!(result.cpu.r[20] > 0);
}

#[test]
fn timed_usart_rx_deadline_matches_reference_without_toolchain() {
    let mut a = irq_loop(mimop_atmega328p::usart::USART_RX_VECT);
    let mut b = irq_loop(mimop_atmega328p::usart::USART_RX_VECT);
    for sys in [&mut a, &mut b] {
        sys.usart0.io_write(0xc1, 0x90); // RXEN and RXCIE
        sys.set_uart_rx_baud_override(Some(1_000_000));
    }
    let (result, _) = compare_varied_slices(a, b, &[7, 300, 16000, 3, 1000], |i, a, b| {
        if i == 1 {
            assert_eq!(a.push_uart_rx_timed(0x55), b.push_uart_rx_timed(0x55));
        }
    });
    assert!(result.cpu.r[20] > 0);
}

#[test]
fn eeprom_ready_deadline_matches_reference_without_toolchain() {
    let mut a = irq_loop(mimop_atmega328p::eeprom::EE_READY_VECT);
    let mut b = irq_loop(mimop_atmega328p::eeprom::EE_READY_VECT);
    for sys in [&mut a, &mut b] {
        sys.eeprom.set_write_cycles(200);
        sys.eeprom.io_write(0x40, 0x55);
        sys.eeprom.io_write(0x3f, 0x0c); // EERIE, EEMPE
        sys.eeprom.io_write(0x3f, 0x0a); // EERIE, EEPE
        sys.eeprom.take_pending_cpu_stall_cycles();
    }
    let (result, _) = compare_varied_slices(a, b, &[7, 300, 16000, 3, 1000], |_, _, _| {});
    assert!(result.cpu.r[20] > 0);
}

#[test]
fn cached_two_word_second_word_patch_matches_reference() {
    let mut a = Atmega328pSystem::new();
    let mut b = Atmega328pSystem::new();
    for sys in [&mut a, &mut b] {
        word(sys, 0, 0x9000); // LDS r0, 0x0100
        word(sys, 1, 0x0100);
        word(sys, 2, 0xcffd); // RJMP -3
        sys.bus
            .write8(&mimop_atmega328p::bus::AvrBusCtx, 0x0100, 0x11)
            .unwrap();
        sys.bus
            .write8(&mimop_atmega328p::bus::AvrBusCtx, 0x0101, 0x22)
            .unwrap();
    }
    let (b, _) = compare_varied_slices(a, b, &[7, 300, 16_000, 3, 1000], |i, a, b| {
        if i == 1 {
            word(a, 1, 0x0101);
            word(b, 1, 0x0101);
        }
    });
    assert_eq!(b.cpu.r[0], 0x22);
}

fn live_byte(sys: &Atmega328pSystem, addr: u64) -> u8 {
    sys.read_memory_u64(addr, MemWidth::U8).unwrap() as u8
}

#[test]
fn live_memory_reflects_cpu_timer_unowned_io_and_sram() {
    let mut sys = Atmega328pSystem::new();
    // LDI r16,0x87; OUT SREG,r16; OUT SPL,r16; OUT GPIOR0,r16.
    for (pc, opcode) in [0xe807, 0xbf0f, 0xbf0d, 0xbb0e, 0x0000]
        .into_iter()
        .enumerate()
    {
        word(&mut sys, pc, opcode);
    }
    sys.timer0.io_write(TimerBase::Timer0, 0x45, 1);
    sys.step_one();
    assert_eq!(live_byte(&sys, 16), 0x87);
    sys.step_one();
    assert_eq!(live_byte(&sys, 0x5f), 0x87);
    sys.step_one();
    assert_eq!(live_byte(&sys, 0x5d), 0x87);
    sys.step_one();
    assert_eq!(live_byte(&sys, 0x3e), 0x87);
    assert_eq!(
        live_byte(&sys, 0x46),
        sys.timer0.io_read(TimerBase::Timer0, 0x46).unwrap()
    );
    assert!(live_byte(&sys, 0x46) > 0);
    assert_eq!(live_byte(&sys, 0x100), 0);
}

#[test]
fn cached_flash_mutation_and_two_word_skip_match_reference() {
    let mut a = Atmega328pSystem::new();
    let mut b = Atmega328pSystem::new();
    for sys in [&mut a, &mut b] {
        word(sys, 0, 0xcfff); // RJMP -1, populate cache at PC 0.
    }
    compare_one(&mut a, &mut b);
    compare_one(&mut a, &mut b);
    for sys in [&mut a, &mut b] {
        word(sys, 0, 0xe001); // LDI r16,1, with identical second word.
        word(sys, 1, 0x1000); // CPSE r0,r0
        word(sys, 2, 0x9000); // LDS r0,0x0100 (two words)
        word(sys, 3, 0x0100);
        word(sys, 4, 0xe002); // LDI r16,2
    }
    compare_one(&mut a, &mut b);
    compare_one(&mut a, &mut b);
    assert_eq!(a.cpu.pc, 4);
    compare_one(&mut a, &mut b);
    assert_eq!(a.cpu.r[16], 2);
}

#[test]
fn pending_timer_interrupt_after_sei_and_reti_matches_reference() {
    let mut a = Atmega328pSystem::new();
    let mut b = Atmega328pSystem::new();
    for sys in [&mut a, &mut b] {
        word(sys, 0, 0x9478); // SEI
        word(sys, 1, 0x0000); // instruction during inhibit
        word(sys, 2, 0x0000); // IRQ entry after this instruction
        word(sys, 32, 0x9518); // Timer0 overflow vector: RETI
        sys.timer0.io_write(TimerBase::Timer0, 0x46, 0xfe);
        sys.timer0.io_write(TimerBase::Timer0, 0x6e, 1);
        sys.timer0.io_write(TimerBase::Timer0, 0x45, 1);
    }
    for _ in 0..6 {
        compare_one(&mut a, &mut b);
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]
    #[test]
    fn memory_and_stack_boundary_reference_equivalence(
        opcode in prop::sample::select(vec![
            0x900c,0x900d,0x900e,0x9009,0x900a,0x8008,0x9001,0x9002,0x8000,
            0x920c,0x920d,0x920e,0x9209,0x920a,0x8208,0x9201,0x9202,0x8200,
            0x9000,0x9200,0x920f,0x900f,0xd000,0x9509,0x9508,0x9518,0x940e,
        ]),
        ptr in prop_oneof![0u16..0x21, 0xe0u16..0x111, 0x8f0u16..0x911, any::<u16>()],
        sp in prop_oneof![0u16..0x106, 0x8f8u16..0x906, any::<u16>()],
        address in prop_oneof![0u16..0x110, 0x8f0u16..0x910, any::<u16>()],
    ) {
        let mut a = Atmega328pSystem::new();
        let mut b = Atmega328pSystem::new();
        for sys in [&mut a, &mut b] {
            word(sys, 0, opcode);
            word(sys, 1, address);
            sys.cpu.sp = sp;
            sys.cpu.set_x_reg(ptr);
            sys.cpu.set_y_reg(ptr);
            sys.cpu.set_z_reg(ptr);
        }
        prop_assert_eq!(a.step_one_reference(), b.step_one());
        prop_assert_eq!(a.debug_state_fingerprint(), b.debug_state_fingerprint());
        for addr in 0..0x100 {
            prop_assert_eq!(a.read_memory_u64(addr, MemWidth::U8), b.read_memory_u64(addr, MemWidth::U8));
        }
    }
}

fn compare_one(a: &mut Atmega328pSystem, b: &mut Atmega328pSystem) {
    assert_eq!(a.step_one_reference(), b.step_one());
    assert_eq!(a.debug_state_fingerprint(), b.debug_state_fingerprint());
    for addr in 0..0x100 {
        assert_eq!(
            a.read_memory_u64(addr, MemWidth::U8),
            b.read_memory_u64(addr, MemWidth::U8),
            "{addr:#x}"
        );
    }
}

fn compare(mut reference: Atmega328pSystem, mut fast: Atmega328pSystem, steps: usize) {
    for i in 0..steps {
        assert_eq!(reference.step_one_reference(), fast.step_one(), "step {i}");
        assert_eq!(
            reference.debug_state_fingerprint(),
            fast.debug_state_fingerprint(),
            "step {i}"
        );
        assert_eq!(
            reference.usart0.drain_tx(),
            fast.usart0.drain_tx(),
            "UART step {i}"
        );
        if i < 64 {
            for addr in 0..0x100 {
                assert_eq!(
                    reference.read_memory_u64(addr, MemWidth::U8),
                    fast.read_memory_u64(addr, MemWidth::U8),
                    "memory {addr:#x} step {i}"
                );
            }
        }
        if reference.is_halted() {
            break;
        }
    }
}

#[test]
fn watchdog_reset_during_irq_entry_leaves_eifr_clear_until_first_instruction() {
    let mut reference = Atmega328pSystem::new();
    let mut fast = Atmega328pSystem::new();
    for sys in [&mut reference, &mut fast] {
        word(sys, 0, 0xb31c); // IN r17, EIFR
        word(sys, 1, 0xcffe); // RJMP .-2
        sys.wdt.set_timeout_cycles(0, 2);
        sys.wdt_system_reset();
        sys.cpu.sreg = 0x80;
        sys.timer0.timsk = 1;
        sys.timer0.tifr = 1;
    }
    let mut reset_count = 0;
    for step in 0..40 {
        assert_eq!(
            reference.step_one_reference(),
            fast.step_one(),
            "step {step}"
        );
        assert_eq!(reference.current_tick, fast.current_tick, "step {step}");
        assert_eq!(reference.cpu.r[17], fast.cpu.r[17], "step {step}");
        assert_eq!(
            reference.debug_state_fingerprint(),
            fast.debug_state_fingerprint(),
            "step {step}: EIFR reference={:?} fast={:?}",
            reference.extint.io_read_raw(0x3c),
            fast.extint.io_read_raw(0x3c),
        );
        if fast.cpu.pc == 0 {
            reset_count += 1;
        }
    }
    assert!(reset_count >= 2);
}

fn compare_slices(mut reference: Atmega328pSystem, mut batched: Atmega328pSystem, slices: usize) {
    let sizes = [1, 2, 5, 17, 1000, 16_000, 31, 4096];
    let mut limit = 0u64;
    for i in 0..slices {
        limit += sizes[i % sizes.len()];
        if i % 13 == 0 {
            let value = if i & 1 == 0 { 1 << 2 } else { 0 };
            reference.gpio.portd.set_pin_input(value);
            batched.gpio.portd.set_pin_input(value);
            reference
                .adc
                .set_channel_voltage_mv(0, (i as u32 * 37) % 5000, 5000);
            batched
                .adc
                .set_channel_voltage_mv(0, (i as u32 * 37) % 5000, 5000);
        }
        if i % 19 == 0 {
            let byte = i as u8;
            reference.push_uart_rx(byte);
            batched.push_uart_rx(byte);
            assert_eq!(
                reference.push_uart_rx_timed(byte),
                batched.push_uart_rx_timed(byte)
            );
        }
        while reference.current_tick.0 < limit && !reference.is_halted() {
            if reference.step_one_reference().is_none() {
                break;
            }
        }
        batched.run_until(mimop::time::Tick(limit));
        assert_eq!(
            reference.debug_state_fingerprint(),
            batched.debug_state_fingerprint(),
            "slice {i}"
        );
        assert_eq!(reference.halt_reason(), batched.halt_reason());
        assert_eq!(reference.usart0.drain_tx(), batched.usart0.drain_tx());
        for addr in 0..0x100 {
            assert_eq!(
                reference.read_memory_u64(addr, MemWidth::U8),
                batched.read_memory_u64(addr, MemWidth::U8),
                "slice {i} addr {addr:#x}"
            );
        }
        if reference.is_halted() {
            break;
        }
    }
}

#[test]
fn run_until_assembled_slice_equivalence() {
    for name in [
        "blink",
        "uart_hello",
        "timer0_irq",
        "timer1_irq",
        "timer2_irq",
        "uart_echo",
        "pointer_chain",
        "call_chain",
        "multibyte_arith",
        "lpm_table",
        "push_pop",
        "lds_sts",
        "bit_ops",
        "pair_arith",
        "reti_restore",
        "mul_chain",
        "muls_chain",
        "mulsu_chain",
        "adc_compute",
        "millis_compute",
        "adc_uart",
        "int0_eeprom_counter",
        "wdt_recovery",
        "wdt_reset_contract",
        "twi_sensor",
    ] {
        let Some(elf) = mimop_testkit::firmware::build_avr_asm(DIR, name) else {
            continue;
        };
        let mut a = Atmega328pSystem::new();
        let mut b = Atmega328pSystem::new();
        a.load_elf(&elf).unwrap();
        b.load_elf(&elf).unwrap();
        if name == "int0_eeprom_counter" {
            for sys in [&mut a, &mut b] {
                sys.eeprom.set_write_cycles(20);
                sys.eeprom.set_cell(0, 5);
                sys.gpio.portd.set_pin_input(1 << 2);
            }
        }
        if name == "wdt_recovery" || name == "wdt_reset_contract" {
            for sys in [&mut a, &mut b] {
                for i in 0..16 {
                    sys.wdt.set_timeout_cycles(i, 200);
                }
            }
        }
        compare_slices(a, b, 80);
    }
}

#[test]
fn run_until_platformio_slice_equivalence() {
    for name in [
        "blink",
        "analog_serial",
        "wire_sensor",
        "eeprom_int",
        "wdt_safety",
        "compute_bench",
        "timer1_ctc",
        "usart_spam",
    ] {
        let Some(hex) = mimop_testkit::firmware::build_pio_hex(DIR, name) else {
            continue;
        };
        let image = mimop::hex::parse(std::str::from_utf8(&hex).unwrap()).unwrap();
        let mut a = Atmega328pSystem::new();
        let mut b = Atmega328pSystem::new();
        for block in &image.blocks {
            a.load_flash(block.address as usize, &block.bytes);
            b.load_flash(block.address as usize, &block.bytes);
        }
        compare_slices(a, b, if name == "blink" { 800 } else { 80 });
    }
}

#[test]
fn timer_event_bound_is_sound() {
    for config in [0u8, 1, 2, 3, 7, 0xff] {
        for counter in [0u8, 1, 127, 254, 255] {
            for mask in [1u8, 2, 4, 7] {
                let mut timer = Timer8::new();
                timer.tccra = config;
                timer.tccrb = config;
                timer.tcnt = counter;
                timer.ocra = 73;
                timer.ocrb = 200;
                timer.timsk = mask;
                let bound = timer.next_irq_event_in();
                for _ in 0..bound.saturating_sub(1).min(300) {
                    timer.tick();
                    assert!(
                        timer.pending_irq().is_none(),
                        "config={config} counter={counter} mask={mask} bound={bound}"
                    );
                }
            }
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]
    #[test]
    fn random_timer_event_bounds_are_sound(
        tccra in any::<u8>(), tccrb in any::<u8>(), mask in 0u8..8,
        count in any::<u16>(), ocra in any::<u16>(), ocrb in any::<u16>(),
        advance in 0u16..1024,
    ) {
        let mut t8 = Timer8::new();
        t8.tccra = tccra; t8.tccrb = tccrb; t8.timsk = mask;
        t8.tcnt = count as u8; t8.ocra = ocra as u8; t8.ocrb = ocrb as u8;
        for _ in 0..advance { t8.tick(); }
        t8.tifr = 0;
        let k = t8.next_irq_event_in();
        for _ in 0..k.saturating_sub(1).min(2000) {
            t8.tick();
            prop_assert!(t8.pending_irq().is_none());
        }
        let mut t16 = Timer16::new();
        t16.tccra = tccra; t16.tccrb = tccrb; t16.timsk = mask;
        t16.tcnt = count; t16.ocra = ocra; t16.ocrb = ocrb;
        for _ in 0..advance { t16.tick(); }
        t16.tifr = 0;
        let k = t16.next_irq_event_in();
        for _ in 0..k.saturating_sub(1).min(2000) {
            t16.tick();
            prop_assert!(t16.pending_irq().is_none());
        }
    }
}

#[test]
fn run_until_timer_event_on_either_side_of_slice_boundary() {
    for limit in [2u64, 3, 4, 5, 6, 7, 8] {
        let mut a = Atmega328pSystem::new();
        let mut b = Atmega328pSystem::new();
        for sys in [&mut a, &mut b] {
            sys.load_flash(0, &[0; 16]);
            word(sys, 2, 0xb100); // IN r16,TCNT0: slow instruction near overflow
            sys.timer0.tccrb = 1;
            sys.timer0.tcnt = 0xfc;
            sys.timer0.timsk = 1;
        }
        while a.current_tick.0 < limit && !a.is_halted() {
            if a.step_one_reference().is_none() {
                break;
            }
        }
        b.run_until(mimop::time::Tick(limit));
        assert_eq!(
            a.debug_state_fingerprint(),
            b.debug_state_fingerprint(),
            "limit={limit}"
        );
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]
    #[test]
    fn random_flash_run_until_reference_equivalence(
        words in prop::collection::vec(prop_oneof![4 => any::<u16>(), 2 => prop::sample::select(vec![0xe001,0x0000,0xcfff,0x1000,0x9000,0x9200,0x9478,0x94f8,0x9508,0x9518])], 1..64),
        sp in 0u16..0x900,
        limit in 1u64..250,
    ) {
        let mut a = Atmega328pSystem::new();
        let mut b = Atmega328pSystem::new();
        for (i, opcode) in words.iter().enumerate() { word(&mut a, i, *opcode); word(&mut b, i, *opcode); }
        a.cpu.sp = sp; b.cpu.sp = sp;
        while a.current_tick.0 < limit && !a.is_halted() {
            if a.step_one_reference().is_none() { break; }
        }
        b.run_until(mimop::time::Tick(limit));
        prop_assert_eq!(a.debug_state_fingerprint(), b.debug_state_fingerprint());
    }
}

#[test]
fn assembled_firmware_reference_equivalence() {
    for name in [
        "blink",
        "uart_hello",
        "timer0_irq",
        "timer1_irq",
        "timer2_irq",
        "uart_echo",
        "pointer_chain",
        "call_chain",
        "multibyte_arith",
        "lpm_table",
        "push_pop",
        "lds_sts",
        "bit_ops",
        "pair_arith",
        "reti_restore",
        "mul_chain",
        "muls_chain",
        "mulsu_chain",
        "adc_compute",
        "millis_compute",
        "adc_uart",
        "int0_eeprom_counter",
        "wdt_recovery",
        "wdt_reset_contract",
    ] {
        let Some(elf) = mimop_testkit::firmware::build_avr_asm(DIR, name) else {
            continue;
        };
        let mut a = Atmega328pSystem::new();
        let mut b = Atmega328pSystem::new();
        a.load_elf(&elf).unwrap();
        b.load_elf(&elf).unwrap();
        if name == "uart_echo" {
            for byte in b"abc" {
                a.push_uart_rx(*byte);
                b.push_uart_rx(*byte);
            }
        }
        if name == "wdt_reset_contract" {
            for sys in [&mut a, &mut b] {
                for i in 0..16 {
                    sys.wdt.set_timeout_cycles(i, 2000);
                }
            }
        }
        compare(a, b, 12_000);
    }
}

#[test]
fn platformio_reference_equivalence() {
    for name in [
        "blink",
        "analog_serial",
        "wire_sensor",
        "eeprom_int",
        "wdt_safety",
        "compute_bench",
        "timer1_ctc",
        "usart_spam",
    ] {
        let Some(hex) = mimop_testkit::firmware::build_pio_hex(DIR, name) else {
            continue;
        };
        let image = mimop::hex::parse(std::str::from_utf8(&hex).unwrap()).unwrap();
        let mut a = Atmega328pSystem::new();
        let mut b = Atmega328pSystem::new();
        for block in &image.blocks {
            a.load_flash(block.address as usize, &block.bytes);
            b.load_flash(block.address as usize, &block.bytes);
        }
        if name == "analog_serial" {
            a.adc.set_channel_voltage_mv(0, 2500, 5000);
            b.adc.set_channel_voltage_mv(0, 2500, 5000);
        }
        compare(a, b, 12_000);
    }
}

#[test]
fn interrupt_eeprom_and_watchdog_traces() {
    use mimop_atmega328p::twi::MemSlave;
    for name in [
        "int0_eeprom_counter",
        "wdt_recovery",
        "wdt_reset_contract",
        "twi_sensor",
    ] {
        let Some(elf) = mimop_testkit::firmware::build_avr_asm(DIR, name) else {
            continue;
        };
        let mut a = Atmega328pSystem::new();
        let mut b = Atmega328pSystem::new();
        a.load_elf(&elf).unwrap();
        b.load_elf(&elf).unwrap();
        if name == "int0_eeprom_counter" {
            a.eeprom.set_write_cycles(20);
            b.eeprom.set_write_cycles(20);
            a.eeprom.set_cell(0, 5);
            b.eeprom.set_cell(0, 5);
            a.gpio.portd.set_pin_input(1 << 2);
            b.gpio.portd.set_pin_input(1 << 2);
        }
        if name == "wdt_recovery" || name == "wdt_reset_contract" {
            for i in 0..16 {
                let cycles = if name == "wdt_reset_contract" {
                    2000
                } else {
                    200
                };
                a.wdt.set_timeout_cycles(i, cycles);
                b.wdt.set_timeout_cycles(i, cycles);
            }
        }
        if name == "twi_sensor" {
            a.twi.set_action_cycles(2);
            b.twi.set_action_cycles(2);
            a.set_twi_bus(Box::new(MemSlave::new(0x68, vec![0xab, 0xcd])));
            b.set_twi_bus(Box::new(MemSlave::new(0x68, vec![0xab, 0xcd])));
        }
        for step in 0..10_000 {
            if name == "int0_eeprom_counter" && step == 1000 {
                a.gpio.portd.set_pin_input(0);
                b.gpio.portd.set_pin_input(0);
            }
            assert_eq!(a.step_one_reference(), b.step_one(), "{name} step {step}");
            if step % 100 == 0 {
                assert_eq!(
                    a.debug_state_fingerprint(),
                    b.debug_state_fingerprint(),
                    "{name} step {step}"
                );
            }
            assert_eq!(a.usart0.drain_tx(), b.usart0.drain_tx());
            if a.is_halted() {
                break;
            }
        }
        assert_eq!(
            a.debug_state_fingerprint(),
            b.debug_state_fingerprint(),
            "{name} final"
        );
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]
    #[test]
    fn random_flash_reference_equivalence(words in prop::collection::vec(prop_oneof![4 => any::<u16>(), 2 => prop::sample::select(vec![0x900c,0x900d,0x900e,0x9009,0x900a,0x9001,0x9002,0x8208,0x920c,0x920d,0x920e,0x920f,0x900f,0x9508,0x9518,0x9509,0x940e,0x9000,0x9200,0xb80f,0xb90d,0x9a25,0x9478,0x94f8,0x1000])], 1..128), regs in prop::collection::vec(any::<u8>(), 32..33), sp in prop_oneof![0u16..0x110, 0x8f0u16..0x910, any::<u16>()], ptr in prop_oneof![0u16..0x120, 0x8e0u16..0x920, any::<u16>()]) {
        let mut a = Atmega328pSystem::new();
        let mut b = Atmega328pSystem::new();
        for (i, word) in words.iter().enumerate() {
            a.flash[i*2..i*2+2].copy_from_slice(&word.to_le_bytes());
            b.flash[i*2..i*2+2].copy_from_slice(&word.to_le_bytes());
        }
        a.cpu.r.copy_from_slice(&regs);
        b.cpu.r.copy_from_slice(&regs);
        a.cpu.sp = sp;
        b.cpu.sp = sp;
        for sys in [&mut a, &mut b] {
            sys.cpu.set_x_reg(ptr);
            sys.cpu.set_y_reg(ptr);
            sys.cpu.set_z_reg(ptr);
        }
        for _ in 0..32 {
            prop_assert_eq!(a.step_one_reference(), b.step_one());
            prop_assert_eq!(a.debug_state_fingerprint(), b.debug_state_fingerprint());
            for addr in 0..0x100 {
                prop_assert_eq!(a.read_memory_u64(addr, MemWidth::U8), b.read_memory_u64(addr, MemWidth::U8));
            }
            if a.is_halted() { break; }
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]
    #[test]
    fn peripheral_advance_matches_ticks(config in any::<u8>(), count in any::<u16>(), ocr in any::<u16>(), n in 0u64..5000) {
        let mut t0 = Timer8::new();
        t0.io_write(TimerBase::Timer0, 0x44, config);
        t0.io_write(TimerBase::Timer0, 0x45, config >> 3);
        t0.io_write(TimerBase::Timer0, 0x46, count as u8);
        t0.io_write(TimerBase::Timer0, 0x47, ocr as u8);
        t0.io_write(TimerBase::Timer0, 0x48, (ocr >> 8) as u8);
        t0.io_write(TimerBase::Timer0, 0x6e, config);
        for _ in 0..(count & 0x03ff) { t0.tick(); }
        t0.io_write(TimerBase::Timer0, 0x45, config); // may change divisor mid-prescale
        let mut slow = t0.clone();
        let got = t0.advance(n);
        let mut expected = false;
        for _ in 0..n { expected |= slow.tick(); }
        prop_assert_eq!(got, expected);
        prop_assert_eq!(format!("{t0:?}"), format!("{slow:?}"));

        let mut t2 = Timer8::new_timer2();
        t2.io_write(TimerBase::Timer2, 0xb0, config);
        t2.io_write(TimerBase::Timer2, 0xb1, config >> 3);
        t2.io_write(TimerBase::Timer2, 0xb2, count as u8);
        t2.io_write(TimerBase::Timer2, 0xb3, ocr as u8);
        t2.io_write(TimerBase::Timer2, 0xb4, (ocr >> 8) as u8);
        for _ in 0..(count & 0x03ff) { t2.tick(); }
        t2.io_write(TimerBase::Timer2, 0xb1, config);
        let mut slow = t2.clone(); let got = t2.advance(n);
        let mut expected = false; for _ in 0..n { expected |= slow.tick(); }
        prop_assert_eq!(got, expected);
        prop_assert_eq!(format!("{t2:?}"), format!("{slow:?}"));

        let mut t1 = Timer16::new();
        t1.tccra = config; t1.tccrb = config >> 3; t1.tcnt = count; t1.ocra = ocr; t1.ocrb = ocr.rotate_left(8); t1.timsk = config;
        for _ in 0..(count & 0x03ff) { t1.tick(); }
        t1.tccrb = config;
        let mut slow = t1.clone(); let got = t1.advance(n);
        let mut expected = false; for _ in 0..n { expected |= slow.tick(); }
        prop_assert_eq!(got, expected);
        prop_assert_eq!(format!("{t1:?}"), format!("{slow:?}"));

        let mut adc = AvrAdc::new();
        adc.io_write(0x7c, config);
        adc.io_write(0x7a, 0xc0 | (config & 0x47)); // ADEN + ADSC, varied prescaler/trigger
        let mut slow = adc.clone(); let got = adc.advance(n);
        let mut expected = false; for _ in 0..n { expected |= slow.tick(); }
        prop_assert_eq!(got, expected); prop_assert_eq!(format!("{adc:?}"), format!("{slow:?}"));

        let mut spi = AvrSpi::new(); spi.io_write(0x4c, 0x50 | (config & 0x03)); spi.io_write(0x4e, count as u8);
        let pins = mimop_atmega328p::gpio::GpioPort::default();
        let mut slow = spi.clone(); let got = spi.advance(n, &pins, true);
        let mut expected = false; for _ in 0..n { expected |= slow.advance(1, &pins, true); }
        prop_assert_eq!(got, expected); prop_assert_eq!(format!("{spi:?}"), format!("{slow:?}"));

        let mut twi = AvrTwi::new(); twi.io_write(0xbc, 0xa4 | (config & 0x01)); // TWINT + TWSTA + TWEN
        let mut slow = twi.clone(); let got = twi.advance(n, &mut EmptyBus);
        let mut expected = false; for _ in 0..n { expected |= slow.tick(&mut EmptyBus); }
        prop_assert_eq!(got, expected); prop_assert_eq!(format!("{twi:?}"), format!("{slow:?}"));

        let mut ee = AvrEeprom::new();
        ee.io_write(0x40, config);
        ee.io_write(0x41, count as u8);
        ee.io_write(0x3f, 0x04); // EEMPE window
        if config & 1 != 0 { ee.io_write(0x3f, 0x02); } // active write
        let mut slow = ee.clone(); let got = ee.advance(n);
        let mut expected = false; for _ in 0..n { expected |= slow.tick(); }
        prop_assert_eq!(got, expected); prop_assert_eq!(format!("{ee:?}"), format!("{slow:?}"));

        let mut uart = AvrUsart::new();
        uart.io_write(0xc1, 0x10); // RXEN0
        uart.io_write(0xc4, config);
        uart.inject_rx_after_frame(count as u8);
        let mut slow = uart.clone(); let got = uart.advance(n);
        let mut expected = false; for _ in 0..n { expected |= slow.tick(); }
        prop_assert_eq!(got, expected); prop_assert_eq!(format!("{uart:?}"), format!("{slow:?}"));

        let mut wdt = AvrWatchdog::new(); wdt.io_write(0x60, 0x18); wdt.io_write(0x60, config);
        let mut slow = wdt.clone(); let got = wdt.advance(n);
        let mut expected = false; for _ in 0..n { expected |= slow.tick(); }
        prop_assert_eq!(got, expected); prop_assert_eq!(format!("{wdt:?}"), format!("{slow:?}"));

        let mut ac = AvrAnalogComparator::new(); ac.io_write(0x50, config);
        ac.set_ain0_mv(count as u32); ac.set_ain1_mv(ocr as u32);
        let mut slow = ac.clone(); let got = ac.advance(n, false, false, None);
        let mut expected = false; for _ in 0..n { expected |= slow.tick(false, false, None); }
        prop_assert_eq!(got, expected); prop_assert_eq!(format!("{ac:?}"), format!("{slow:?}"));
    }
}

fn compare_io_program(code: &[u16], setup: impl Fn(&mut Atmega328pSystem), slices: &[u64]) {
    compare_io_program_with_inputs(code, setup, slices, |_, _, _| {});
}

fn inject_inputs(i: usize, a: &mut Atmega328pSystem, b: &mut Atmega328pSystem) {
    assert_eq!(a.push_uart_rx_timed(i as u8), b.push_uart_rx_timed(i as u8));
    for sys in [a, b] {
        sys.gpio.portd.set_pin_input(((i & 1) << 2) as u8);
        sys.adc.set_channel_raw(0, ((i * 137) & 1023) as u16);
    }
}

fn compare_io_program_with_inputs(
    code: &[u16],
    setup: impl Fn(&mut Atmega328pSystem),
    slices: &[u64],
    before_slice: impl FnMut(usize, &mut Atmega328pSystem, &mut Atmega328pSystem),
) {
    assert!(compare_program_with_inputs(code, setup, slices, before_slice) > 0);
}

fn compare_program_with_inputs(
    code: &[u16],
    setup: impl Fn(&mut Atmega328pSystem),
    slices: &[u64],
    before_slice: impl FnMut(usize, &mut Atmega328pSystem, &mut Atmega328pSystem),
) -> u64 {
    let make = || {
        let mut sys = Atmega328pSystem::new();
        sys.cpu.sp = 0x8ff;
        for vector in 1..26 {
            word(&mut sys, vector * 2, 0x9543); // INC r20
            word(&mut sys, vector * 2 + 1, 0x9518); // RETI
        }
        sys.cpu.pc = 64;
        for (i, &op) in code.iter().enumerate() {
            word(&mut sys, 64 + i, op);
        }
        word(&mut sys, 64 + code.len(), 0xcfff);
        setup(&mut sys);
        sys
    };
    let (result, _) = compare_varied_slices(make(), make(), slices, before_slice);
    result.window_io_accesses()
}

#[test]
fn window_io_edges() {
    for first in [12, 17, 31, 63] {
        let slices = [first, 1, 2, 7, 21, 64, 180];
        // Initial NOP samples pins. Complete a conversion during LDS ADCL.
        compare_io_program(
            &[0, 0x9100, 0x78, 0x9110, 0x79, 0x9120, 0x7a],
            |s| {
                s.adc.set_channel_raw(0, 911);
                s.adc.io_write(0x7a, 0xc0);
                s.adc.advance(48);
            },
            &slices,
        );
        // Complete the conversion during ADCH with the earlier ADCL latch armed.
        compare_io_program(
            &[0, 0x9100, 0x78, 0x9110, 0x79, 0x9120, 0x79],
            |s| {
                s.adc.set_channel_raw(0, 911);
                s.adc.io_write(0x7a, 0xc0);
                s.adc.advance(46);
            },
            &slices,
        );
        // Finish RX during LDS UDR0, then poll UCSR0A and transmit.
        compare_io_program(
            &[0, 0x9100, 0xc6, 0x9110, 0xc0, 0x9300, 0xc6],
            |s| {
                s.usart0.io_write(0xc1, 0x18);
                s.usart0.io_write(0xc4, 0);
                s.usart0.inject_rx_after_frame(0xab);
                s.usart0.advance(158);
            },
            &slices,
        );
        // Poll RXC0 (SBRS r16,7) until a frame arrives, then transmit.
        compare_io_program(
            &[0, 0x9100, 0xc0, 0xff07, 0xcffc, 0x9310, 0xc6],
            |s| {
                s.cpu.r[17] = 0x5a;
                s.usart0.io_write(0xc1, 0x18);
                s.usart0.io_write(0xc4, 0);
                s.usart0.inject_rx_after_frame(0xab);
            },
            &slices,
        );
        // Poll TCNT0 and TIFR0 on both sides of overflow.
        for prescale in [1, 2] {
            compare_io_program(
                &[0, 0x9100, 0x46, 0x9110, 0x35, 0xcffb],
                |s| {
                    s.timer0.tcnt = 254;
                    s.timer0.tccrb = prescale;
                },
                &slices,
            );
        }
        // Unmask a latched overflow with I already set or immediately after SEI.
        for sei in [0, 0x9478] {
            compare_io_program(
                &[0, sei, 0x9300, 0x6e],
                |s| {
                    s.cpu.sreg = if sei == 0 { 128 } else { 0 };
                    s.timer0.tifr = 1;
                    s.cpu.r[16] = 1;
                },
                &slices,
            );
        }
        // Move the armed compare interrupt from count 200 to count 10.
        compare_io_program(
            &[0, 0x9300, 0x47],
            |s| {
                // Record TCNT0 on ISR entry so late delivery stays observable.
                let vector = mimop_atmega328p::timer::TIMER0_COMPA_VECT as usize * 2;
                word(s, vector, 0x9120);
                word(s, vector + 1, 0x46);
                word(s, vector + 2, 0x9518);
                s.timer0.ocra = 200;
                s.timer0.timsk = 2;
                s.timer0.tccrb = 1;
                s.cpu.r[16] = 10;
                s.cpu.sreg = 128;
            },
            &slices,
        );
        // Drive PD2 high with both INT0 and PCINT2 armed.
        compare_io_program(
            &[0, 0x9300, 0x2a, 0x9300, 0x2b, 0x9110, 0x29],
            |s| {
                s.extint.io_write(0x69, 1);
                s.extint.io_write(0x3d, 1);
                s.extint.io_write(0x68, 4);
                s.extint.io_write(0x6d, 4);
                s.cpu.r[16] = 4;
                s.cpu.sreg = 128;
            },
            &slices,
        );
        // Enable ADIE after conversion completion has set ADIF.
        compare_io_program(
            &[0, 0x9300, 0x7a],
            |s| {
                s.adc.io_write(0x7a, 0xc0);
                s.adc.advance(50);
                s.cpu.r[16] = 0x88;
                s.cpu.sreg = 128;
            },
            &slices,
        );
        // Route AC through ADC0 by clearing ADEN, then select ADC1.
        compare_io_program(
            &[0, 0x9300, 0x7a, 0x9310, 0x7c],
            |s| {
                s.ac.set_ain0_mv(1200);
                s.ac.set_ain1_mv(2500);
                s.adc.set_channel_voltage_mv(1, 3000, 5000);
                s.adc.io_write(0x7a, 128);
                s.adc.io_write(0x7b, 64);
                s.cpu.r[17] = 1;
            },
            &slices,
        );
        // Leave an SPSR read flag, access GPIOR through X/Y/Z, then
        // skip two-word stores with SBIC PINB and SBIS TIFR0.
        compare_io_program(
            &[
                0, 0x9150, 0x4d, 0x930c, 0x8118, 0x8320, 0x913c, 0x9918, 0x9300, 0x4a, 0x9ba8,
                0x9300, 0x4b,
            ],
            |s| {
                s.cpu.r[16] = 0xa5;
                s.cpu.r[18] = 0x5a;
                s.cpu.r[26] = 0x3e;
                s.cpu.r[28] = 0x3e;
                s.cpu.r[30] = 0x4a;
                s.timer0.tifr = 1;
            },
            &slices,
        );
        // Poll ADSC until a masked conversion completes.
        compare_io_program(
            &[0, 0x9100, 0x7a, 0xfd06, 0xcffc],
            |s| {
                s.adc.io_write(0x7a, 0xc0);
            },
            &slices,
        );
    }
}

#[test]
fn alternating_window_reads() {
    let mut code = vec![0]; // Initial pin sampling.
    for _ in 0..3 {
        code.extend([0x9100, 0x7a, 0x9110, 0x46, 0x9120, 0xc0]); // ADCSRA, TCNT0, UCSR0A
    }
    code.extend([0x9300, 0x3e]); // Store the sampled ADCSRA in GPIOR0, forcing a flush.
    for first in [8, 15, 64] {
        compare_io_program(
            &code,
            |s| {
                s.timer0.tccrb = 2; // divide by 8
                s.adc.io_write(0x7a, 0xc0);
                s.adc.advance(40); // completion between ADCSRA reads
                s.usart0.io_write(0xc1, 0x10);
                s.usart0.io_write(0xc4, 0);
                s.usart0.inject_rx_after_frame(0xab);
                s.usart0.advance(150);
            },
            &[first, 32, 64],
        );
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]
    #[test]
    fn mixed_window_io(
        ops in prop::collection::vec((any::<u8>(), any::<u8>(), any::<bool>()), 8..80),
        config in any::<u8>(),
        slices in prop::collection::vec(1u64..80, 4..16),
    ) {
        let addresses = [
            0x23, 0x24, 0x25, 0x26, 0x27, 0x28, 0x29, 0x2a, 0x2b, 0x35, 0x36, 0x37,
            0x3e, 0x44, 0x45, 0x46, 0x47, 0x48, 0x4a, 0x4b, 0x6e, 0x6f, 0x70, 0x78,
            0x79, 0x7a, 0x7b, 0x7c, 0x7e, 0x80, 0x81, 0x82, 0xb0, 0xb1, 0xb2, 0xb3,
            0xb4, 0xc0, 0xc1, 0xc2, 0xc4, 0xc5, 0xc6, 0x84, 0x4d,
        ];
        let mut code = vec![0, 0x9100, 0x3e, if config & 128 != 0 { 0x9478 } else { 0 }];
        for (index, value, write) in ops {
            let k = u16::from(value);
            code.extend([0xe000 | ((k & 0xf0) << 4) | (k & 15), 0x9513]); // LDI r16,k; INC r17
            let addr = addresses[index as usize % addresses.len()];
            code.extend([if write { 0x9300 } else { 0x9110 }, addr]);
        }
        let mut limits = vec![12];
        limits.extend(slices);
        limits.push(400);
        compare_program_with_inputs(&code, |s| {
            s.timer0.tccrb = 1 + (config & 3);
            s.timer0.timsk = config & 7;
            s.adc.io_write(0x7a, config | 0xc0);
            s.usart0.io_write(0xc1, config | 0x10);
            s.usart0.io_write(0xc4, 0);
            s.usart0.inject_rx_after_frame(config);
        }, &limits, |_, _, _| {});
    }
}

#[test]
fn port_bit_modify_after_pin_toggle() {
    compare_io_program_with_inputs(
        &[0, 0xb903, 0x9a29, 0x9a28, 0x9a20, 0, 0],
        |s| s.cpu.r[16] = 1,
        &[16, 30],
        inject_inputs,
    );
}

#[test]
fn timer_flags_bit_modify_after_overflow() {
    for modify in [0x9aa9, 0x98a9] {
        // SBI or CBI TIFR0,1
        let mut code = vec![0; 10];
        code.extend([modify, 0xb315]); // IN r17,TIFR0
        compare_io_program_with_inputs(
            &code,
            |s| {
                s.timer0.tcnt = 250;
                s.timer0.tccrb = 1;
                s.timer0.ocra = 1;
                s.timer0.ocrb = 2;
            },
            &[20, 30],
            inject_inputs,
        );
    }
}

#[test]
fn port_bit_edges_with_external_interrupts() {
    // Drive PD2 as an output, then raise and lower it.
    compare_io_program_with_inputs(
        &[0, 0x9a52, 0x9a5a, 0, 0x985a, 0],
        |s| {
            s.extint.io_write(0x69, 1); // INT0 on either edge
            s.extint.io_write(0x3d, 1);
            s.extint.io_write(0x68, 4);
            s.extint.io_write(0x6d, 4);
            s.cpu.sreg = 128;
        },
        &[15, 12, 80],
        inject_inputs,
    );
}

fn reg_io(op: u16, reg: u16, addr: u16) -> u16 {
    op | (reg << 4) | ((addr & 0x30) << 5) | (addr & 15)
}

#[test]
fn pin_reads_after_window_port_writes() {
    for pin in [3, 6, 9] {
        let code = [
            0,
            0,
            0,
            0,
            reg_io(0xb800, 16, pin + 1),
            reg_io(0xb800, 16, pin + 2),
            reg_io(0xb000, 17, pin),
            0,
            0,
        ];
        compare_io_program(&code, |s| s.cpu.r[16] = 1, &[14, 30]);
    }
}

#[test]
fn short_io_register_addressing() {
    for addr in [0x26, 0x15, 3, 4, 5, 0x1e] {
        // TCNT0, TIFR0, PINB, DDRB, PORTB, GPIOR0
        let mut code = vec![0, reg_io(0xb800, 16, addr), reg_io(0xb000, 17, addr)];
        if addr < 32 {
            // bit instructions encode a five-bit address
            for op in [0x9a00, 0x9900, 0x9800, 0x9b00] {
                code.extend([op | (addr << 3), 0x9523]); // INC r18 makes skips observable
            }
        }
        compare_io_program(
            &code,
            |s| {
                s.cpu.r[16] = 0xa5;
                s.timer0.tccrb = 1;
            },
            &[32, 22],
        );
    }
}

#[test]
fn compute_firmware_with_slice_inputs() {
    for name in ["adc_compute", "millis_compute"] {
        let Some(elf) = mimop_testkit::firmware::build_avr_asm(DIR, name) else {
            continue;
        };
        let make = || {
            let mut s = Atmega328pSystem::new();
            s.load_elf(&elf).unwrap();
            s.usart0.io_write(0xc1, 0x10);
            s
        };
        compare_varied_slices(
            make(),
            make(),
            &[17, 300, 3100, 16000, 31000],
            inject_inputs,
        );
    }
}

/// A frame changes PD1. PCIF2 is set at each change that PCMSK2 selects, with PCIE2 off too.
#[test]
fn transmitted_bits_set_the_pin_change_flag() {
    // LDI r16,0; STS UDR0,r16; LDI r17,4; then OUT PCIFR,r17; IN r18,PCIFR; ADD r19,r18
    let clear = [0xbb1b, 0xb32b, 0x0f32];
    let code: Vec<_> = [0xe000, 0x9300, 0xc6, 0xe014]
        .into_iter()
        .chain(clear.into_iter().cycle().take(300))
        .collect();
    for pcicr in [0, 4] {
        for slices in [&[700][..], &[90, 7, 31, 160, 412]] {
            compare_program_with_inputs(
                &code,
                |s| {
                    s.extint.io_write(0x68, pcicr);
                    s.extint.io_write(0x6d, 1 << 1);
                    s.usart0.io_write(0xc1, 0x18);
                },
                slices,
                |_, _, _| {},
            );
        }
    }
    // The flag stays until an instruction looks at it.
    compare_program_with_inputs(
        &[0xe000, 0x9300, 0xc6],
        |s| {
            s.extint.io_write(0x6d, 1 << 1);
            s.usart0.io_write(0xc1, 0x18);
        },
        &[60, 90, 90, 90],
        |_, _, _| {},
    );
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]
    #[test]
    fn mixed_window_io_addressing_modes(
        ops in prop::collection::vec((0..10u8, 0x20..=0xffu16, any::<u8>()), 8..64),
        interrupts in any::<[u8;6]>(),
    ) {
        let mut code = vec![0, 0x9100, 0x3e, 0x9478]; // guaranteed classified access before SEI
        for (form, data, value) in ops {
            let addr = (data - 0x20) & 63;
            let k = u16::from(value);
            code.push(0xe000 | ((k & 0xf0) << 4) | (k & 15)); // LDI r16,value
            match form {
                0 => code.push(reg_io(0xb000,17,addr)),
                1 => code.push(reg_io(0xb800,16,addr)),
                2..=5 => {
                    let op = [0x9a00,0x9800,0x9900,0x9b00][usize::from(form-2)];
                    code.extend([op | ((addr & 31) << 3) | (k & 7), 0x9523]);
                }
                6 | 7 => {
                    let x = addr + 0x20;
                    code.extend([0xe0a0 | ((x & 0xf0)<<4) | (x & 15), // LDI XL,x (XH starts zero)
                        if form == 6 {0x911c} else {0x930c}]);
                }
                _ => code.extend([if form == 8 {0x9110} else {0x9300},data]),
            }
        }
        compare_program_with_inputs(&code, |s| {
            for (addr,value) in [0x69,0x68,0x6b,0x6c,0x6d,0x3d].into_iter().zip(interrupts) {
                s.extint.io_write(addr,value);
            }
            s.timer0.tccrb=1;
            s.timer2.tccrb=1;
            s.adc.io_write(0x7a,0xe0);
            s.usart0.io_write(0xc1,0x18);
        }, &[12,19,50,80,160,400], inject_inputs);
    }
}
