use super::*;

fn parked() -> Rp2350System {
    let mut sys = Rp2350System::new();
    enable_pads(&mut sys, &[1, 25, 33]);
    // Tests in this module also mutate the public PWM/ADC models directly.
    sys.periph.mark_apb_active();
    sys.bus
        .sram_mut()
        .load(0x2000_0000, &0xe7feu16.to_le_bytes());
    let CpuCore::Arm(cpu) = &mut sys.core0 else {
        unreachable!()
    };
    cpu.reg.set_pc(0x2000_0000);
    cpu.reg.set_sp_main(0x2008_0000);
    sys
}

#[test]
fn pwm_batch_anchor_is_flushed_on_return() {
    let mut sys = parked();
    sys.periph.pwm_mut().write(0, 1);
    sys.run_until(Tick(1000));
    assert!(!sys.periph.pwm().is_lazy());
    assert!(sys.batched_ticks() > 900);
}

fn cpu_narrow_write(sys: &mut Rp2350System, address: u32, value: u32, width: u32) {
    let mut effects = BusEffects::default();
    let mut bus = SystemBus {
        bus: &mut sys.bus,
        periph: &mut sys.periph,
        dma: &mut sys.dma,
        monitor: &mut sys.global_monitor,
        tick: sys.current_tick,
        local: CoreBusBinding {
            arm_privileged: Some(true),
            nvic: &mut sys.nvic0,
            scs: &mut sys.scs0,
            irq_mask: crate::nvic::IrqMask::default(),
            core_id: 0,
        },
        effects: &mut effects,
    };
    match width {
        1 => bus.write8(&(), address, value as u8).unwrap(),
        2 => bus.write16(&(), address, value as u16).unwrap(),
        _ => unreachable!(),
    }
}

#[test]
fn narrow_i2c_clear_write_keeps_pending_interrupt() {
    let mut sys = parked();
    let _ = sys.periph.i2c0.read_data_cmd();
    assert_ne!(sys.periph.i2c0.raw_intr_stat() & 1, 0);
    cpu_narrow_write(&mut sys, I2C0_BASE + 0x44, 0, 1);
    assert_ne!(sys.periph.i2c0.raw_intr_stat() & 1, 0);
}

#[test]
fn narrow_adc_writes_keep_fifo_and_sticky_flags() {
    let mut sys = parked();
    sys.periph.adc.set_channel_mv(0, 3300);
    sys.periph.adc.write(Tick(0), 8, 1);
    sys.periph.adc.write(Tick(0), 0, 5);
    sys.periph.adc.step(Tick(300));
    assert_eq!((sys.periph.adc.debug_read(8) >> 16) & 0xf, 1);
    cpu_narrow_write(&mut sys, ADC_BASE + 0x0c, 0, 1);
    assert_eq!((sys.periph.adc.debug_read(8) >> 16) & 0xf, 1);
    let _ = sys.periph.adc.read(0x0c);
    let _ = sys.periph.adc.read(0x0c);
    sys.periph.adc.write(Tick(300), 0, 1 | (1 << 3));
    sys.periph.adc.step(Tick(1800));
    assert_eq!(sys.periph.adc.debug_read(8) & (3 << 10), 3 << 10);
    cpu_narrow_write(&mut sys, ADC_BASE + 8, 1, 2);
    assert_eq!(sys.periph.adc.debug_read(8) & (3 << 10), 3 << 10);
}

#[test]
fn narrow_pwm_w1c_alias_and_plain_rw() {
    let mut sys = parked();
    for slice in [0, 8] {
        let base = slice * 0x14;
        sys.periph.pwm.write(base + 4, 0x10);
        sys.periph.pwm.write(base + 0x10, 0);
        sys.periph.pwm.write(base, 1);
    }
    sys.periph.pwm.step();
    assert_eq!(sys.periph.pwm.read(0xf4) & 0x101, 0x101);
    cpu_narrow_write(&mut sys, PWM_BASE + 0xf4, 1, 1);
    assert_eq!(sys.periph.pwm.read(0xf4) & 0x101, 0x100);

    sys.periph.pwm.write(0x0c, 0x1234_5678);
    cpu_narrow_write(&mut sys, PWM_BASE + 0x0d, 0xab, 1);
    assert_eq!(sys.periph.pwm.read(0x0c), 0x1234_ab78);
    cpu_narrow_write(&mut sys, PWM_BASE + 0x300c, 0x08, 1);
    assert_eq!(sys.periph.pwm.read(0x0c), 0x1234_ab70);
}

#[test]
fn dma_narrow_pwm_alias_clears_only_selected_lane() {
    let mut sys = parked();
    sys.periph.pwm.write(0x0c, 0x1234_5678);
    sys.bus.sram_mut().load(0x2000_1000, &[0x08]);
    for (offset, value) in [
        (0, 0x2000_1000),
        (4, PWM_BASE + 0x300c),
        (8, 1),
        (12, 1 | (0x3f << 17)),
    ] {
        sys.dma.write_reg(offset, value, WriteKind::Normal);
    }
    sys.step_one();
    assert_eq!(sys.periph.pwm.read(0x0c), 0x1234_5670);
}

#[test]
fn decode_pwm_adc_aliases_and_rp2350_registers() {
    for (base, pwm) in [(0x400a_0000, false), (0x400a_8000, true)] {
        for (alias, kind) in [
            (0, WriteKind::Normal),
            (0x1000, WriteKind::Xor),
            (0x2000, WriteKind::Set),
            (0x3000, WriteKind::Clr),
        ] {
            let region = decode_mmio(base + alias);
            assert_eq!(
                region,
                if pwm {
                    MmioRegion::Pwm {
                        offset: 0,
                        write_kind: kind,
                    }
                } else {
                    MmioRegion::Adc {
                        offset: 0,
                        write_kind: kind,
                    }
                }
            );
        }
    }
    let mut sys = parked();
    assert_eq!(sys.periph.pwm.read(0xec), 0xffff);
    sys.periph.pwm.write(0x104, 1 << 11);
    assert_eq!(sys.periph.pwm.read(0x104), 1 << 11);
}

#[test]
fn adc_atomic_alias_preserves_unrelated_sticky_status() {
    let mut sys = parked();
    let adc = MmioRegion::Adc {
        offset: 8,
        write_kind: WriteKind::Set,
    };
    sys.periph.adc.write(Tick(0), 8, 1);
    sys.periph.adc.read(0xc);
    assert_ne!(sys.periph.adc.debug_read(8) & (1 << 10), 0);
    assert!(sys.periph.apb_write(adc, 1 << 3, Tick(0)));
    assert_ne!(sys.periph.adc.debug_read(8) & (1 << 10), 0);
    assert!(sys.periph.apb_write(adc, 1 << 10, Tick(0)));
    assert_eq!(sys.periph.adc.debug_read(8) & (1 << 10), 0);
    sys.periph.adc.write(Tick(0), 0, 1 | (1 << 3));
    sys.periph.adc.step(Tick(1500));
    assert_ne!(sys.periph.adc.debug_read(8) & (1 << 11), 0);
    assert!(sys.periph.apb_write(adc, 1 << 3, Tick(1500)));
    assert_ne!(sys.periph.adc.debug_read(8) & (1 << 11), 0);
    assert!(sys.periph.apb_write(adc, 1 << 11, Tick(1500)));
    assert_eq!(sys.periph.adc.debug_read(8) & (1 << 11), 0);
    assert_eq!(mimop_rp_common::adc::w1c_mask(0), 1 << 10);
}

#[test]
fn adc_clock_and_pwm_dma_leniencies_are_reported() {
    let mut sys = parked();
    assert!(!sys.leniencies().contains(&Leniency::AdcFixedClock));
    sys.periph.adc.write(Tick(0), 0, 1);
    assert!(sys.leniencies().contains(&Leniency::AdcFixedClock));
    assert!(!sys.leniencies().contains(&Leniency::PwmDreqUnmodelled));
    sys.dma.write_reg(0, 0x2000_0000, WriteKind::Normal);
    sys.dma.write_reg(4, 0x2000_0100, WriteKind::Normal);
    sys.dma.write_reg(8, 1, WriteKind::Normal);
    sys.dma.write_reg(12, 1 | (32 << 17), WriteKind::Normal);
    assert!(sys.leniencies().contains(&Leniency::PwmDreqUnmodelled));
}

#[test]
fn public_adc_mutation_activates_apb_but_host_voltage_does_not() {
    let mut sys = Rp2350System::new();
    assert!(!sys.periph.apb_active);
    sys.periph.set_adc_channel_mv(0, 1650);
    assert!(!sys.periph.apb_active);
    sys.periph.adc_mut().write(Tick(0), 0, 1 | 4);
    assert!(sys.periph.apb_active);
    assert_eq!(sys.periph.adc().next_due(), Some(Tick(300)));
}

#[test]
fn adc_ready_timing_matches_batched_and_single_ticks() {
    for batched in [false, true] {
        let mut sys = parked();
        sys.periph.adc.set_channel_mv(0, 3300);
        sys.periph.adc.write(sys.current_tick, 0, 5);
        for _ in 0..300 {
            if batched {
                sys.run_until(Tick(sys.current_tick.0 + 1));
            } else {
                sys.step_one();
            }
        }
        assert_ne!(sys.periph.adc.debug_read(0) & 0x100, 0);
        assert_eq!(sys.periph.adc.debug_read(4), 0xfff);
    }
}

#[test]
fn cpu_str_ldr_and_aliases_reach_pwm_adc() {
    let mut sys = parked();
    let CpuCore::Arm(cpu) = &mut sys.core0 else {
        unreachable!()
    };
    // STR r0,[r1]; LDR r2,[r1]; B .
    sys.bus
        .sram_mut()
        .load(0x2000_0000, &[0x08, 0x60, 0x0a, 0x68, 0xfe, 0xe7]);
    cpu.reg.r[0] = 1;
    cpu.reg.r[1] = PWM_BASE;
    sys.step_one();
    sys.step_one();
    let CpuCore::Arm(cpu) = &sys.core0 else {
        unreachable!()
    };
    assert_eq!(cpu.reg.r[2] & 1, 1);
    assert!(sys.periph.pwm.slice_enabled(0));

    let mut effects = BusEffects::default();
    let mut bus = SystemBus {
        bus: &mut sys.bus,
        periph: &mut sys.periph,
        dma: &mut sys.dma,
        monitor: &mut sys.global_monitor,
        tick: sys.current_tick,
        local: CoreBusBinding {
            arm_privileged: Some(true),
            nvic: &mut sys.nvic0,
            scs: &mut sys.scs0,
            irq_mask: crate::nvic::IrqMask::default(),
            core_id: 0,
        },
        effects: &mut effects,
    };
    bus.write32(&(), PWM_BASE + 0x3000, 1).unwrap();
    assert_eq!(bus.read32(&(), PWM_BASE).unwrap() & 1, 0);
    bus.write32(&(), PWM_BASE + 0x2000, 1).unwrap();
    assert_eq!(bus.read32(&(), PWM_BASE).unwrap() & 1, 1);
    bus.write32(&(), PWM_BASE + 0x1000, 1).unwrap();
    assert_eq!(bus.read32(&(), PWM_BASE).unwrap() & 1, 0);
    bus.write32(&(), PWM_BASE + 0x104, 1 << 11).unwrap();
    assert_eq!(bus.read32(&(), PWM_BASE + 0x104).unwrap(), 1 << 11);
    assert_eq!(bus.read32(&(), PWM_BASE + 0xec).unwrap(), 0xffff);
    bus.write32(&(), ADC_BASE + 0x2000, 1).unwrap();
    assert_eq!(bus.read32(&(), ADC_BASE).unwrap() & 1, 1);
    bus.write32(&(), ADC_BASE + 0x1000, 1).unwrap();
    assert_eq!(bus.read32(&(), ADC_BASE).unwrap() & 1, 0);

    let mut adc_cpu = parked();
    adc_cpu
        .bus
        .sram_mut()
        .load(0x2000_0000, &[0x08, 0x60, 0x0a, 0x68, 0xfe, 0xe7]);
    let CpuCore::Arm(cpu) = &mut adc_cpu.core0 else {
        unreachable!()
    };
    cpu.reg.r[0] = 5;
    cpu.reg.r[1] = ADC_BASE;
    adc_cpu.step_one();
    adc_cpu.step_one();
    let CpuCore::Arm(cpu) = &adc_cpu.core0 else {
        unreachable!()
    };
    assert_eq!(cpu.reg.r[2] & 1, 1);
    assert_eq!(adc_cpu.periph.adc.next_due(), Some(Tick(300)));
}

#[test]
fn adc_fifo_dma_irq_and_reset_keep_host_input() {
    let mut sys = parked();
    let CpuCore::Arm(core1) = &mut sys.core1 else {
        unreachable!()
    };
    core1.reg.set_pc(0x2000_0000);
    core1.reg.set_sp_main(0x2008_0000);
    sys.core1_running = true;
    sys.periph.adc.set_channel_mv(0, 3300);
    sys.periph
        .adc
        .write(sys.current_tick, 8, 1 | (1 << 3) | (1 << 24));
    sys.periph.adc.write(sys.current_tick, 0x18, 1);
    sys.periph.adc.write(sys.current_tick, 0, 9);
    for (offset, value) in [
        (0, ADC_BASE + 0xc),
        (4, 0x2000_1000),
        (8, 1),
        (12, 1 | (2 << 2) | (1 << 6) | ((DREQ_ADC as u32) << 17)),
    ] {
        sys.dma.write_reg(offset, value, WriteKind::Normal);
    }
    sys.run_until(Tick(1000));
    assert_eq!(
        sys.bus.sram().read32(0x2000_1000),
        Some(0xfff),
        "adc={:#x} fcs={:#x} dreq={} active={} tick={}",
        sys.periph.adc.debug_read(4),
        sys.periph.adc.debug_read(8),
        sys.periph.adc.dreq_asserted(),
        sys.dma.has_active_channels(),
        sys.current_tick.0
    );
    assert!(sys.nvic0.is_pending(35));
    assert!(sys.nvic1.is_pending(35));
    assert_ne!(sys.irq_lines[0] & (1u64 << 35), 0);
    sys.apply_reset_domains(0, 1);
    assert_eq!(sys.periph.adc.debug_read(4), 0);
    sys.periph.adc.write(sys.current_tick, 0, 5);
    sys.run_until(Tick(sys.current_tick.0 + 300));
    assert_eq!(sys.periph.adc.debug_read(4), 0xfff);
}

#[test]
fn pwm_gpio_wrap_irq_b_pin_and_reset() {
    let mut sys = parked();
    for pin in [25, 33] {
        sys.periph
            .io_bank0
            .write(IO_BANK0_BASE + 4 + pin * 8, FUNCSEL_PWM as u32);
    }
    for slice in [4, 8] {
        let base = slice * 0x14;
        sys.periph.pwm.write(base + 0x10, 3);
        sys.periph.pwm.write(base + 0x0c, 2 << 16);
        sys.periph.pwm.write(base, 1);
    }
    sys.periph.pwm.write(0xf8, 1 << 4);
    sys.periph.pwm.write(0x104, 1 << 8);
    sys.step_one();
    assert_ne!(sys.resolved_gpio.out() & (1 << 25), 0);
    assert_ne!(sys.resolved_gpio_hi.out() & 2, 0);
    sys.step_one();
    assert_eq!(sys.resolved_gpio.out() & (1 << 25), 0);
    assert_eq!(sys.resolved_gpio_hi.out() & 2, 0);
    sys.step_one();
    sys.step_one();
    assert_ne!(sys.irq_lines[0] & (1 << 8), 0);
    assert_ne!(sys.irq_lines[0] & (1 << 9), 0);
    sys.periph.pwm.write(0xf4, (1 << 4) | (1 << 8));
    sys.step_one();
    assert_eq!(sys.irq_lines[0] & ((1 << 8) | (1 << 9)), 0);
    sys.apply_reset_domains(0, 1 << 16);
    assert!(!sys.periph.pwm.has_any_enabled());

    let mut edge = parked();
    edge.periph.pwm.write(0x10, 0xffff);
    edge.periph.pwm.write(0, 1 | (2 << 4));
    edge.set_external_gpio_input(0);
    edge.step_one();
    edge.set_external_gpio_input(1 << 1);
    edge.step_one();
    assert_eq!(edge.periph.pwm.counter(0), 1);
    edge.set_external_gpio_input(0);
    edge.step_one();
    edge.set_external_gpio_input(1 << 1);
    edge.step_one();
    assert_eq!(edge.periph.pwm.counter(0), 2);

    let mut hi_edge = parked();
    hi_edge.periph.pwm.write(8 * 0x14, 1 | (2 << 4));
    hi_edge.set_external_gpio_input(0);
    hi_edge.step_one();
    hi_edge.set_external_gpio_input(1u64 << 33);
    hi_edge.step_one();
    assert_eq!(hi_edge.periph.pwm.counter(8), 1);
}

#[test]
fn pwm_function_selected_b_pins_count_host_edges() {
    let mut sys = parked();
    for (pin, slice) in [(1, 0), (33, 8)] {
        sys.periph
            .io_bank0
            .write(IO_BANK0_BASE + 4 + pin * 8, FUNCSEL_PWM as u32);
        sys.periph.pwm.write(slice * 0x14 + 0x10, 0xffff);
        sys.periph.pwm.write(slice * 0x14, 1 | (2 << 4));
    }
    sys.set_external_gpio_input(0);
    sys.step_one();
    for expected in 1..=2 {
        sys.set_external_gpio_input((1 << 1) | (1u64 << 33));
        sys.step_one();
        assert_eq!(sys.periph.pwm.counter(0), expected);
        assert_eq!(sys.periph.pwm.counter(8), expected);
        assert!(!sys.resolved_gpio.pin_oe(1));
        assert!(!sys.resolved_gpio_hi.pin_oe(1));
        sys.set_external_gpio_input(0);
        sys.step_one();
    }
}

#[test]
fn pwm_divmode_write_refreshes_resolved_gpio_oe() {
    let mut sys = parked();
    sys.periph
        .io_bank0
        .write(IO_BANK0_BASE + 12, FUNCSEL_PWM as u32);
    sys.periph.pwm_mut().write(0, 1);
    sys.step_one();
    assert!(sys.resolved_gpio.pin_oe(1));
    sys.periph.pwm_mut().write(0, 1 | (1 << 4));
    sys.step_one();
    assert!(!sys.resolved_gpio.pin_oe(1));
}

#[test]
fn adc_package_temperature_and_fifo_pop() {
    let mut a = parked();
    a.periph.adc.set_temp_code(0x456);
    a.periph.adc.write(a.current_tick, 0, 1 | 2 | 4 | (4 << 12));
    a.run_until(Tick(300));
    assert_eq!(a.periph.adc.debug_read(4), 0x456);
    a.periph.adc.set_channel_mv(0, 3300);
    a.periph.adc.write(a.current_tick, 8, 1 | (1 << 24));
    a.periph.adc.write(a.current_tick, 0, 1 | 4);
    a.run_until(Tick(600));
    assert_eq!(a.periph.adc.debug_read(0xc), 0xfff);
    let mut effects = BusEffects::default();
    let mut bus = SystemBus {
        bus: &mut a.bus,
        periph: &mut a.periph,
        dma: &mut a.dma,
        monitor: &mut a.global_monitor,
        tick: a.current_tick,
        local: CoreBusBinding {
            arm_privileged: Some(true),
            nvic: &mut a.nvic0,
            scs: &mut a.scs0,
            irq_mask: crate::nvic::IrqMask::default(),
            core_id: 0,
        },
        effects: &mut effects,
    };
    assert_eq!(bus.read32(&(), ADC_BASE + 0xc).unwrap(), 0xfff);
    assert_eq!(bus.read32(&(), ADC_BASE + 0xc).unwrap(), 0);

    let mut variant = crate::errata::ChipVariant::rp2350_default();
    variant.package = Package::Qfn80;
    let mut b = Rp2350System::with_arch_and_errata(
        ArchSel::default(),
        crate::errata::ErrataConfig::new(variant),
    )
    .unwrap();
    b.periph.adc.set_temp_code(0x789);
    b.periph.adc.write(b.current_tick, 0, 1 | 2 | 4 | (8 << 12));
    b.periph.adc.step(Tick(300));
    assert_eq!(b.periph.adc.debug_read(4), 0x789);
}

#[test]
fn adc_ready_polling_firmware_completes_at_same_tick() {
    let sys = parked();
    assert_eq!(pio_poll_value(&sys.periph, ADC_BASE, 4), None);
    assert_eq!(pio_poll_value(&sys.periph, PWM_BASE + 8, 4), None);
    fn make() -> Rp2350System {
        let mut sys = parked();
        let code: [u16; 5] = [0x6808, 0x4210, 0xd0fc, 0x6018, 0xe7fe];
        for (i, word) in code.iter().enumerate() {
            sys.bus
                .sram_mut()
                .load(0x2000_0000 + (i as u32) * 2, &word.to_le_bytes());
        }
        let CpuCore::Arm(cpu) = &mut sys.core0 else {
            unreachable!()
        };
        cpu.reg.r[1] = ADC_BASE;
        cpu.reg.r[2] = 1 << 8;
        cpu.reg.r[3] = 0x2000_1000;
        sys.periph.adc.write(Tick(0), 0, 5);
        sys
    }
    let mut single = make();
    let mut batched = make();
    let mut one_shot = make();
    one_shot.run_until(Tick(310));
    for tick in 1..=310 {
        single.step_one();
        batched.run_until(Tick(tick));
        assert_eq!(
            single.bus.sram().read32(0x2000_1000),
            batched.bus.sram().read32(0x2000_1000)
        );
    }
    assert_eq!(single.bus.sram().read32(0x2000_1000), Some(0x101));
    assert_eq!(batched.poll_ff_ticks(), 0);
    assert_eq!(one_shot.bus.sram().read32(0x2000_1000), Some(0x101));
    assert_eq!(one_shot.poll_ff_ticks(), 0);
}

#[test]
fn pwm_adc_combined_batch_matches_step_one() {
    fn make() -> Rp2350System {
        let mut sys = parked();
        for (i, word) in [0x602cu16, 0x6008, 0xe7fe].iter().enumerate() {
            sys.bus
                .sram_mut()
                .load(0x2000_0000 + 2 * i as u32, &word.to_le_bytes());
        }
        // STR r2,[r3] clears the PWM wrap latch before exception return.
        sys.bus
            .sram_mut()
            .load(0x2000_1000, &0x601au16.to_le_bytes());
        sys.bus
            .sram_mut()
            .load(0x2000_1002, &0x4770u16.to_le_bytes());
        sys.bus
            .sram_mut()
            .load(0x2000_2060, &0x2000_1001u32.to_le_bytes());
        sys.scs0.write(0xd08, 0x2000_2000);
        sys.nvic0.write_reg(0x100, 1 << 8);
        let CpuCore::Arm(cpu) = &mut sys.core0 else {
            unreachable!()
        };
        cpu.reg.r[0] = 5;
        cpu.reg.r[1] = ADC_BASE;
        cpu.reg.r[2] = 1 << 4;
        cpu.reg.r[3] = PWM_BASE + 0xf4;
        cpu.reg.r[4] = 1;
        cpu.reg.r[5] = PWM_BASE + 4 * 0x14;
        sys.periph
            .io_bank0
            .write(IO_BANK0_BASE + 4 + 25 * 8, FUNCSEL_PWM as u32);
        let base = 4 * 0x14;
        sys.periph.pwm.write(base + 0x10, 3);
        sys.periph.pwm.write(base + 0x0c, 2 << 16);
        sys.periph.pwm.write(0xf8, 1 << 4);
        sys.periph.adc.set_channel_mv(0, 1650);
        sys
    }
    let mut single = make();
    let mut batched = make();
    batched.run_until(Tick(350));
    for _ in 0..350 {
        single.step_one();
    }
    assert_eq!(single.periph.pwm.counter(4), batched.periph.pwm.counter(4));
    assert_eq!(single.resolved_gpio.out(), batched.resolved_gpio.out());
    assert_eq!(single.nvic0.pending_word(0), batched.nvic0.pending_word(0));
    assert_eq!(
        single.periph.adc.debug_read(4),
        batched.periph.adc.debug_read(4)
    );
    assert_eq!(
        single.bus.sram().read32(0x2000_0000),
        batched.bus.sram().read32(0x2000_0000)
    );
}

#[test]
fn dma_can_write_pwm_compare_register() {
    let mut sys = parked();
    sys.bus
        .sram_mut()
        .load(0x2000_1000, &0x0002_0001u32.to_le_bytes());
    for (offset, value) in [
        (0, 0x2000_1000),
        (4, PWM_BASE + 0x0c),
        (8, 1),
        (12, 1 | (2 << 2) | (1 << 4) | (0x3f << 17)),
    ] {
        sys.dma.write_reg(offset, value, WriteKind::Normal);
    }
    sys.step_one();
    assert_eq!(sys.periph.pwm.read(0x0c), 0x0002_0001);
}

#[test]
fn watchdog_peripheral_domain_resets_adc_pwm_without_losing_voltage() {
    let mut sys = parked();
    sys.periph.adc.set_channel_mv(0, 3300);
    sys.periph.adc.write(Tick(0), 0, 5);
    sys.periph.pwm.write(0, 1);
    sys.apply_reset_domains(1 << 4, 0);
    assert!(!sys.periph.pwm.has_any_enabled());
    assert_eq!(sys.periph.adc.debug_read(4), 0);
    sys.periph.adc.write(sys.current_tick, 0, 5);
    sys.run_until(Tick(300));
    assert_eq!(sys.periph.adc.debug_read(4), 0xfff);
}
