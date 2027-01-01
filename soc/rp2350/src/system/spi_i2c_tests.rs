use super::*;

#[test]
fn apb_decode_preserves_spi_i2c_aliases() {
    for (base, index) in [(SPI0_BASE, 0), (SPI1_BASE, 1)] {
        assert_eq!(
            decode_mmio(base + 0x08),
            MmioRegion::Spi {
                index,
                offset: 8,
                write_kind: WriteKind::Normal
            }
        );
        assert_eq!(
            decode_mmio(base + 0x2004),
            MmioRegion::Spi {
                index,
                offset: 4,
                write_kind: WriteKind::Set
            }
        );
    }
    for (base, index) in [(I2C0_BASE, 0), (I2C1_BASE, 1)] {
        assert_eq!(
            decode_mmio(base + 0x10),
            MmioRegion::I2c {
                index,
                offset: 0x10,
                write_kind: WriteKind::Normal
            }
        );
        assert_eq!(
            decode_mmio(base + 0x3010),
            MmioRegion::I2c {
                index,
                offset: 0x10,
                write_kind: WriteKind::Clr
            }
        );
    }
}

fn parked_system() -> Rp2350System {
    let mut sys = Rp2350System::new();
    sys.periph
        .sysctrl
        .clocks
        .write(0x48, 2048, WriteKind::Normal, 0);
    sys.periph.spi0.write(16, 2);
    sys.periph.spi1.write(16, 2);
    // Tests in this module also mutate the public SPI/I2C models directly.
    sys.periph.mark_apb_active();
    sys.bus
        .sram_mut()
        .load(0x2000_0000, &0xE7FEu16.to_le_bytes());
    let CpuCore::Arm(cpu) = &mut sys.core0 else {
        unreachable!()
    };
    cpu.reg.set_pc(0x2000_0000);
    cpu.reg.set_sp_main(0x2008_0000);
    sys
}

#[test]
fn untouched_apb_stays_inactive_through_firmware_ticks() {
    let mut sys = Rp2350System::new();
    sys.bus
        .sram_mut()
        .load(0x2000_0000, &0xe7feu16.to_le_bytes());
    let CpuCore::Arm(cpu) = &mut sys.core0 else {
        unreachable!()
    };
    cpu.reg.set_pc(0x2000_0000);
    cpu.reg.set_sp_main(0x2008_0000);
    assert!(!sys.periph.apb_active);
    sys.run_until(Tick(32));
    assert!(!sys.periph.apb_active);
}

#[test]
fn host_i2c_overflow_marks_activity_and_routes_reset_mask_irq() {
    let mut sys = Rp2350System::new();
    sys.bus
        .sram_mut()
        .load(0x2000_0000, &0xe7feu16.to_le_bytes());
    let CpuCore::Arm(cpu) = &mut sys.core0 else {
        unreachable!()
    };
    cpu.reg.set_pc(0x2000_0000);
    cpu.reg.set_sp_main(0x2008_0000);
    assert!(!sys.periph.apb_active);
    for _ in 0..17 {
        sys.periph.inject_i2c_rx(0, 0x42);
    }
    assert!(sys.periph.apb_active);
    sys.step_one();
    assert!(sys.nvic0.is_pending(36));
}

#[test]
fn cpu_and_dma_apb_writes_mark_activity() {
    for address in [
        SPI0_BASE,
        I2C0_BASE,
        ADC_BASE,
        PWM_BASE,
        SPI1_BASE + 0x2000,
        I2C1_BASE + 0x3000,
        ADC_BASE + 0x1000,
        PWM_BASE + 0x2000,
    ] {
        let mut sys = Rp2350System::new();
        start_clk_adc(&mut sys);
        // STR r0, [r1]; B .
        sys.bus
            .sram_mut()
            .load(0x2000_0000, &[0x08, 0x60, 0xfe, 0xe7]);
        let CpuCore::Arm(cpu) = &mut sys.core0 else {
            unreachable!()
        };
        cpu.reg.set_pc(0x2000_0000);
        cpu.reg.set_sp_main(0x2008_0000);
        cpu.reg.r[0] = 0;
        cpu.reg.r[1] = address;
        assert!(!sys.periph.apb_active);
        sys.step_one();
        assert!(sys.periph.apb_active, "CPU write at {address:#x}");

        let mut dma_sys = Rp2350System::new();
        start_clk_adc(&mut dma_sys);
        dma_sys
            .bus
            .sram_mut()
            .load(0x2000_1000, &0u32.to_le_bytes());
        for (offset, value) in [
            (0, 0x2000_1000),
            (4, address),
            (8, 1),
            (12, 1 | (2 << 2) | (2 << 6) | (0x3f << 17)),
        ] {
            dma_sys.dma.write_reg(offset, value, WriteKind::Normal);
        }
        assert!(!dma_sys.periph.apb_active);
        dma_sys.step_one();
        assert!(dma_sys.periph.apb_active, "DMA write at {address:#x}");
    }
}

#[test]
fn cpu_spi_loopback_aliases_and_destructive_read() {
    for base in [SPI0_BASE, SPI1_BASE] {
        let mut sys = parked_system();
        let mut effects = BusEffects::default();
        let mut sb = SystemBus {
            bus: &mut sys.bus,
            periph: &mut sys.periph,
            dma: &mut sys.dma,
            monitor: &mut sys.global_monitor,
            tick: Tick(0),
            local: CoreBusBinding {
                arm_privileged: Some(true),
                nvic: &mut sys.nvic0,
                scs: &mut sys.scs0,
                irq_mask: crate::nvic::IrqMask::default(),
                core_id: 0,
            },
            effects: &mut effects,
        };
        sb.write32(&(), base, 7).unwrap();
        sb.write32(&(), base + 0x2004, 3).unwrap();
        assert_eq!(sb.read32(&(), base + 4).unwrap(), 3);
        sb.write32(&(), base + 0x3004, 1).unwrap();
        assert_eq!(sb.read32(&(), base + 4).unwrap(), 2);
        sb.write32(&(), base + 0x1004, 1).unwrap();
        assert_eq!(sb.read32(&(), base + 4).unwrap(), 3);
        sb.write32(&(), base + 0x2014, 4).unwrap();
        assert_eq!(sb.read32(&(), base + 0x14).unwrap(), 4);
        sb.write32(&(), base + 0x3008, 0x5a).unwrap();
        sb.periph.sync_spi(16);
        sb.tick = Tick(17);
        assert_ne!(sb.read32(&(), base + 0x0c).unwrap() & 4, 0);
        assert_eq!(sb.read32(&(), base + 8).unwrap(), 0x5a);
        assert_eq!(sb.read32(&(), base + 0x0c).unwrap() & 4, 0);
        sb.write8(&(), base + 8, 0x33).unwrap();
        sb.periph.sync_spi(33);
        sb.tick = Tick(34);
        assert_eq!(sb.read32(&(), base + 8).unwrap(), 0x33);
    }
}

#[test]
fn cpu_i2c_data_clear_alias_and_irq_routes() {
    for (base, irq) in [(I2C0_BASE, 36u8), (I2C1_BASE, 37)] {
        let mut sys = parked_system();
        let CpuCore::Arm(cpu) = &mut sys.core1 else {
            unreachable!()
        };
        cpu.reg.set_pc(0x2000_0000);
        cpu.reg.set_sp_main(0x2008_0000);
        sys.core1_running = true;
        {
            let mut effects = BusEffects::default();
            let mut sb = SystemBus {
                bus: &mut sys.bus,
                periph: &mut sys.periph,
                dma: &mut sys.dma,
                monitor: &mut sys.global_monitor,
                tick: Tick(0),
                local: CoreBusBinding {
                    arm_privileged: Some(true),
                    nvic: &mut sys.nvic0,
                    scs: &mut sys.scs0,
                    irq_mask: crate::nvic::IrqMask::default(),
                    core_id: 0,
                },
                effects: &mut effects,
            };
            sb.write32(&(), base + 0x6c, 1).unwrap();
            sb.write32(&(), base + 0x3010, 0x42).unwrap();
            sb.write8(&(), base + 0x10, 0x43).unwrap();
        }
        let i2c = if base == I2C0_BASE {
            &mut sys.periph.i2c0
        } else {
            &mut sys.periph.i2c1
        };
        let tx = i2c.drain_tx();
        // §2.1.5. The replicated 0x43 sets CMD and STOP.
        assert_eq!(tx.len(), 1);
        assert_eq!(tx[0].data, 0x42);
        assert_eq!(i2c.pending_reads(), 1);
        i2c.inject_rx(0x69);
        sys.step_one();
        assert_ne!(sys.irq_lines[0] & (1u64 << irq), 0);
        assert_ne!(sys.irq_lines[1] & (1u64 << irq), 0);
        assert_ne!(
            sys.nvic0.pending_word(irq as usize / 32) & (1 << (irq % 32)),
            0
        );
        assert!(sys.nvic1.is_pending(irq));
        let mut effects = BusEffects::default();
        let mut sb = SystemBus {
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
        assert_eq!(sb.read32(&(), base + 0x10).unwrap(), 0x69);
        assert_eq!(sb.read32(&(), base + 0x10).unwrap(), 0);
        assert_ne!(sb.read32(&(), base + 0x34).unwrap() & 1, 0);
        sb.write32(&(), base + 0x3044, 1).unwrap();
        assert_ne!(sb.read32(&(), base + 0x34).unwrap() & 1, 0);
        let _ = sb.read32(&(), base + 0x44).unwrap();
        assert_eq!(sb.read32(&(), base + 0x34).unwrap() & 1, 0);
    }
}

#[test]
fn spi_i2c_dreq_gates_and_watchdog_domain_reset() {
    let mut sys = parked_system();
    assert!(!dreq_asserted(&sys.periph, DREQ_SPI0_TX));
    sys.periph.spi0.write(0x24, 3);
    assert!(!dreq_asserted(&sys.periph, DREQ_SPI0_TX));
    sys.periph.spi0.write(4, 2);
    assert!(dreq_asserted(&sys.periph, DREQ_SPI0_TX));
    sys.periph.spi0.inject_rx(0x55);
    assert!(dreq_asserted(&sys.periph, DREQ_SPI0_RX));
    sys.periph.i2c0.write(0x88, 3);
    assert!(!dreq_asserted(&sys.periph, DREQ_I2C0_TX));
    sys.periph.i2c0.write(0x6c, 1);
    assert!(dreq_asserted(&sys.periph, DREQ_I2C0_TX));
    sys.periph.i2c0.inject_rx(0x66);
    assert!(dreq_asserted(&sys.periph, DREQ_I2C0_RX));
    sys.periph.spi0.write(4, 3);
    sys.periph.spi1.write(4, 3);
    sys.periph.i2c1.write(0x6c, 1);
    sys.apply_reset_domains(0, (1 << 4) | (1 << 5) | (1 << 18) | (1 << 19));
    assert_eq!(sys.periph.spi0.read(4), 0);
    assert_eq!(sys.periph.spi1.read(4), 0);
    assert!(!sys.periph.i2c0.is_enabled());
    assert!(!sys.periph.i2c1.is_enabled());
}

#[test]
fn spi_i2c_irq_lines_refuse_quiet_window() {
    let mut sys = parked_system();
    sys.periph.spi0.write(0x14, 8);
    assert!(sys.cpu_only_window(Tick(100)).is_none());
    sys.step_one();
    assert_ne!(sys.irq_lines[0] & (1u64 << 31), 0);
    sys.periph.spi0.write(0x14, 0);
    sys.step_one();
    assert_eq!(sys.irq_lines[0] & (1u64 << 31), 0);
}

fn program_dma(sys: &mut Rp2350System, channel: u32, read: u32, write: u32, count: u32, ctrl: u32) {
    let base = channel * 0x40;
    for (offset, value) in [(0, read), (4, write), (8, count), (12, ctrl)] {
        sys.dma.write_reg(base + offset, value, WriteKind::Normal);
    }
}

#[test]
fn dma_spi0_tx_rx_uses_gated_dreqs() {
    let mut sys = parked_system();
    let payload = [0x12, 0x34, 0x56, 0x78];
    sys.bus.sram_mut().load(0x2000_1000, &payload);
    sys.periph.spi0.write(0, 7);
    sys.periph.spi0.write(4, 3);
    program_dma(
        &mut sys,
        0,
        0x2000_1000,
        SPI0_BASE + 8,
        4,
        1 | (1 << 4) | ((DREQ_SPI0_TX as u32) << 17),
    );
    sys.step_one();
    assert_eq!(sys.dma.read_reg(8), 4);
    sys.periph.spi0.write(0x24, 3);
    for _ in 0..80 {
        sys.step_one();
    }
    assert!(!sys.dma.has_active_channels());
    program_dma(
        &mut sys,
        1,
        SPI0_BASE + 8,
        0x2000_2000,
        4,
        1 | (1 << 6) | ((DREQ_SPI0_RX as u32) << 17),
    );
    for _ in 0..80 {
        sys.step_one();
    }
    for (i, byte) in payload.into_iter().enumerate() {
        assert_eq!(sys.bus.read8(&(), 0x2000_2000 + i as u32).unwrap(), byte);
    }
}

#[test]
fn dma_i2c0_tx_rx_uses_enable_and_dma_cr() {
    let mut sys = parked_system();
    sys.bus.sram_mut().load(0x2000_1000, &[0x71, 0x72]);
    program_dma(
        &mut sys,
        0,
        0x2000_1000,
        I2C0_BASE + 0x4000 + IC_DATA_CMD,
        2,
        1 | (1 << 4) | ((DREQ_I2C0_TX as u32) << 17),
    );
    const IC_DMA_TDLR: u32 = 0x8c;
    sys.periph.i2c0.write(IC_DMA_TDLR, 1);
    sys.periph.i2c0.write(0x88, 3);
    sys.step_one();
    assert_eq!(sys.dma.read_reg(8), 2);
    sys.periph.i2c0.write(0x6c, 1);
    for _ in 0..4 {
        sys.step_one();
    }
    let tx = sys.periph.i2c0.drain_tx();
    assert_eq!(
        tx.iter().map(|item| item.data).collect::<Vec<_>>(),
        [0x71, 0x72]
    );
    sys.periph.i2c0.inject_rx(0x73);
    sys.periph.i2c0.inject_rx(0x74);
    program_dma(
        &mut sys,
        1,
        I2C0_BASE + IC_DATA_CMD,
        0x2000_2000,
        2,
        1 | (1 << 6) | ((DREQ_I2C0_RX as u32) << 17),
    );
    for _ in 0..4 {
        sys.step_one();
    }
    assert_eq!(sys.bus.read8(&(), 0x2000_2000).unwrap(), 0x73);
    assert_eq!(sys.bus.read8(&(), 0x2000_2001).unwrap(), 0x74);
}

#[test]
fn spi_irq_run_until_matches_step_one() {
    let make = || {
        let mut sys = parked_system();
        // STR CR0, CR1, DR then wait through the 16-cycle transfer.
        let mut code = vec![0x480cu16, 0x2107, 0x6001, 0x2103, 0x6041, 0x215a, 0x6081];
        code.extend([0xbf00; 17]);
        code.push(0x6882);
        for (i, insn) in code.iter().enumerate() {
            sys.bus
                .sram_mut()
                .load(0x2000_0000 + (i * 2) as u32, &insn.to_le_bytes());
        }
        sys.bus
            .sram_mut()
            .load(0x2000_0034, &SPI0_BASE.to_le_bytes());
        sys.periph.spi0.write(0x14, 8);
        sys
    };
    let (mut reference, mut batched) = (make(), make());
    for _ in 0..25 {
        reference.step_one();
    }
    batched.run_until(Tick(25));
    assert_eq!(reference.current_tick(), batched.current_tick());
    assert_eq!(
        reference.periph.spi0.read(0x1c),
        batched.periph.spi0.read(0x1c)
    );
    assert_eq!(
        reference.nvic0.pending_word(0),
        batched.nvic0.pending_word(0)
    );
    assert_eq!(reference.irq_lines, batched.irq_lines);
    let CpuCore::Arm(cpu) = &batched.core0 else {
        unreachable!()
    };
    assert_eq!(cpu.reg.r[2], 0x5a);
}

#[test]
fn thumb_str_ldr_spi_loopback_on_both_instances() {
    for base in [SPI0_BASE, SPI1_BASE] {
        let mut sys = parked_system();
        // STR CR0, CR1, DR then wait through the 16-cycle transfer.
        let mut code = vec![0x480cu16, 0x2107, 0x6001, 0x2103, 0x6041, 0x215a, 0x6081];
        code.extend([0xbf00; 17]);
        code.push(0x6882);
        for (i, insn) in code.iter().enumerate() {
            sys.bus
                .sram_mut()
                .load(0x2000_0000 + (i * 2) as u32, &insn.to_le_bytes());
        }
        sys.bus.sram_mut().load(0x2000_0034, &base.to_le_bytes());
        for _ in code {
            assert!(sys.step_one());
        }
        let CpuCore::Arm(cpu) = &sys.core0 else {
            unreachable!()
        };
        assert_eq!(cpu.reg.r[2], 0x5a);
        let spi = if base == SPI0_BASE {
            &sys.periph.spi0
        } else {
            &sys.periph.spi1
        };
        assert_eq!(spi.read(0x0c) & 4, 0);
    }
}

#[test]
fn spi_rx_irq_routes_to_both_cores_and_drops_after_drain() {
    for (port, irq) in [(0, 31u8), (1, 32u8)] {
        let mut sys = parked_system();
        let CpuCore::Arm(cpu) = &mut sys.core1 else {
            unreachable!()
        };
        cpu.reg.set_pc(0x2000_0000);
        cpu.reg.set_sp_main(0x2008_0000);
        sys.core1_running = true;
        let spi = if port == 0 {
            &mut sys.periph.spi0
        } else {
            &mut sys.periph.spi1
        };
        spi.write(0x14, 4);
        for byte in 1..=4 {
            spi.inject_rx(byte);
        }
        sys.step_one();
        assert_ne!(sys.irq_lines[0] & (1u64 << irq), 0);
        assert_ne!(sys.irq_lines[1] & (1u64 << irq), 0);
        assert!(sys.nvic0.is_pending(irq));
        assert!(sys.nvic1.is_pending(irq));
        let spi = if port == 0 {
            &mut sys.periph.spi0
        } else {
            &mut sys.periph.spi1
        };
        spi.read_dr();
        sys.step_one();
        assert_eq!(sys.irq_lines[0] & (1u64 << irq), 0);
    }
}

#[test]
fn spi_clock_change_and_reset_during_shift() {
    let mut sys = parked_system();
    let p = &mut sys.periph;
    p.spi0.write(0, 0xc7);
    p.spi0.write(4, 3);
    p.spi0.write(8, 0x5a);
    p.sync_spi(0);
    assert_eq!(p.spi0.due(), 16);
    p.sysctrl.clocks.write(0x4c, 2 << 16, WriteKind::Normal, 4);
    p.sync_spi(4);
    assert_eq!(p.spi0.due(), 28);
    sys.apply_reset_domains(0, 1 << 18);
    assert_eq!(sys.periph.i2c_bus.due(), u64::MAX);
    sys.run_until(Tick(32));
    assert!(!sys.periph.spi0.rx_available());
}

// RP2040 §§4.4.3.8–14, SSPIMSC.RTIM. Split inside the first word.
#[test]
fn serial_deadlines_survive_snapshot_and_random_windows() {
    use mimop::state::SaveState;
    let mut seed = 42u32;
    for format in [0, 1, 2] {
        let mut reference = parked_system();
        let p = &mut reference.periph;
        p.spi0.write(0, 7 | format << 4);
        p.spi0.write(4, 2);
        p.spi0.write(20, 2);
        p.spi0.write(8, 42);
        p.spi0.write(8, 43);
        p.sync_spi(0);
        for _ in 0..5 {
            reference.step_one();
        }
        let mut fast = parked_system();
        fast.restore_state(&reference.save_state().unwrap())
            .unwrap();
        while reference.current_tick().0 < 200 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            for _ in 0..1 + seed % 27 {
                assert!(reference.step_one());
            }
            fast.run_until(reference.current_tick());
            assert_eq!(reference.current_tick(), fast.current_tick());
            for off in [8, 12, 24, 28] {
                assert_eq!(reference.periph.spi0.read(off), fast.periph.spi0.read(off));
            }
            assert_eq!(reference.nvic0.pending_word(0), fast.nvic0.pending_word(0));
        }
        assert_eq!(reference.periph.spi0.mis(), 2);
    }
}

// RP2040 §4.4.3.14. The command precedes the slave's data phase.
#[test]
fn restore_external_master_in_turnaround() {
    use mimop::state::SaveState;
    let mut sys = parked_system();
    let p = &mut sys.periph;
    p.spi1.write(0, 0x2b);
    p.spi1.write(4, 6);
    p.spi_bus
        .input(
            0,
            mimop::board_io::SpiTransfer {
                bus: 1,
                hz: 1_000_000,
                words: vec![0xf1],
            },
        )
        .unwrap();
    p.sync_spi(0);
    sys.run_until(Tick(1250));
    assert_eq!(sys.periph.spi1.read_dr(), 0xf1);
    let mut copy = parked_system();
    copy.restore_state(&sys.save_state().unwrap()).unwrap();
    for s in [&mut sys, &mut copy] {
        s.periph.spi1.write(8, 0xabc);
    }
    sys.run_until(Tick(3200));
    while copy.current_tick() < sys.current_tick() {
        assert!(copy.step_one());
    }
    let result = sys.periph.spi_bus.result().unwrap();
    assert_eq!(result.words, [Some(0xabc)]);
    assert_eq!(copy.periph.spi_bus.result(), Some(result));
}
