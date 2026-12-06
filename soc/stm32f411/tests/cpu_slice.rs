use essiun_core::bus::{BusAccessor, BusError};
use essiun_core::time::Tick;
use essiun_stm32f411::{bus::Stm32f411Bus, memory_map as m, system::Stm32f411System};

#[test]
fn fast_fetch_matches_memory_edges() {
    let mut bus = Stm32f411Bus::new(None);
    bus.load_flash(m::FLASH_SIZE as usize - 2, &[0x34, 0x12]);
    assert_eq!(
        bus.fetch16_fast(&(), m::FLASH_BASE + m::FLASH_SIZE - 2),
        Some(0x1234)
    );
    assert_eq!(bus.fetch16_fast(&(), m::FLASH_SIZE - 2), Some(0x1234));
    assert_eq!(bus.fetch16_fast(&(), m::FLASH_BASE + m::FLASH_SIZE), None);
    assert_eq!(bus.fetch16_fast(&(), m::FLASH_SIZE), None);
    bus.load_sram(m::SRAM_SIZE as usize - 2, &[0x78, 0x56]);
    assert_eq!(
        bus.fetch16_fast(&(), m::SRAM_BASE + m::SRAM_SIZE - 2),
        Some(0x5678)
    );
    assert_eq!(bus.fetch16_fast(&(), m::SRAM_BASE + m::SRAM_SIZE), None);
}

#[test]
fn cpu_executes_and_sleeps_on_wfi() {
    let mut sys = Stm32f411System::new(None);
    let mut image = [0xff; 16];
    image[..4].copy_from_slice(&0x2002_0000u32.to_le_bytes());
    image[4..8].copy_from_slice(&0x0800_0009u32.to_le_bytes());
    image[8..10].copy_from_slice(&0x2007u16.to_le_bytes()); // movs r0, #7
    image[10..12].copy_from_slice(&0xbf30u16.to_le_bytes()); // wfi
    sys.bus_mut().load_flash(0, &image);
    sys.reset().unwrap();
    assert!(sys.step_one());
    assert_eq!(sys.cpu().r[0], 7);
    assert!(sys.step_one());
    assert_eq!(sys.current_tick(), Tick(2));
    assert!(sys.is_sleeping());
}

#[test]
fn scs_is_routed_and_unknown_register_faults() {
    let mut sys = Stm32f411System::new(None);
    assert_eq!(sys.cpu_read32(0xe000_ed00).unwrap(), 0x410f_c241);
    assert_eq!(sys.cpu_read32(0xe000_ed14).unwrap(), 0x200);
    assert_eq!(sys.cpu_read32(0xe000_e004).unwrap(), 2);
    assert!(matches!(
        sys.cpu_read32(0xe000_ed90),
        Err(BusError::Unmapped { .. })
    ));
    assert_eq!(sys.cpu_read32(0xe000_e010), Ok(0));
    assert_eq!(sys.cpu_read32(m::DBGMCU_BASE).unwrap(), 0x1000_6431);
}

#[test]
fn scs_masks_keys_and_w1c() {
    let mut sys = Stm32f411System::new(None);
    sys.cpu_write32(0xe000_ed88, u32::MAX).unwrap();
    assert_eq!(sys.cpu_read32(0xe000_ed88).unwrap(), 0x00f0_0000);
    sys.cpu_write32(0xe000_ed14, u32::MAX).unwrap();
    assert_eq!(sys.cpu_read32(0xe000_ed14).unwrap(), 0x31b);
    sys.cpu_write32(0xe000_ed0c, 0x1234_0704).unwrap();
    assert_eq!(sys.cpu_read32(0xe000_ed0c).unwrap(), 0xfa05_0000);
    sys.cpu_write32(0xe000_ed0c, 0x05fa_0300).unwrap();
    assert_eq!(sys.cpu_read32(0xe000_ed0c).unwrap(), 0xfa05_0300);
    sys.cpu_write32(0xe000_ed18, u32::MAX).unwrap();
    assert_eq!(sys.cpu_read32(0xe000_ed18).unwrap(), 0x00f0_f0f0);
    sys.cpu_write32(0xe000_ed28, u32::MAX).unwrap();
    assert_eq!(sys.cpu_read32(0xe000_ed28).unwrap(), 0);
}

#[test]
fn sram_and_peripheral_bitband() {
    let mut sys = Stm32f411System::new(None);
    sys.cpu_write32(0x2200_000c, 1).unwrap();
    assert_eq!(sys.peek(m::SRAM_BASE, 4), Some(8));
    assert_eq!(sys.cpu_read32(0x2200_000c).unwrap(), 1);
    sys.cpu_write32(0x2200_000c, 2).unwrap();
    assert_eq!(sys.peek(m::SRAM_BASE, 4), Some(0));
    assert!(matches!(
        sys.cpu_read32(0x2240_0000),
        Err(BusError::Unmapped { .. })
    ));
    sys.cpu_write32(m::RCC_BASE + 0x30, 1).unwrap();
    let odr_bit5 = 0x4200_0000 + ((m::GPIOA_BASE + 0x14 - 0x4000_0000) * 32) + 5 * 4;
    sys.cpu_write32(odr_bit5, 1).unwrap();
    assert_eq!(sys.cpu_read32(m::GPIOA_BASE + 0x14).unwrap() & 0x20, 0x20);
}

#[test]
fn usart_frames_follow_af_routing_at_completion() {
    use essiun_stm32f411::gpio::PortId;
    let mut bus = Stm32f411Bus::new(None);
    bus.write32(&(), m::RCC_BASE + 0x30, 1).unwrap();
    bus.write32(&(), m::RCC_BASE + 0x40, 1 << 17).unwrap();
    let moder = bus.read32(&(), m::GPIOA_BASE).unwrap();
    bus.write32(&(), m::GPIOA_BASE, (moder & !(3 << 4)) | 2 << 4)
        .unwrap();
    bus.write32(&(), m::GPIOA_BASE + 0x20, 7 << 8).unwrap();
    bus.write32(&(), m::USART2_BASE + 8, 10).unwrap();
    bus.write32(&(), m::USART2_BASE + 12, 0x2008).unwrap();
    bus.set_now(Tick(100));
    bus.write32(&(), m::USART2_BASE + 4, b'A' as u32).unwrap();
    bus.set_now(Tick(200));
    assert_eq!(bus.take_tx_on_pin(PortId::A, 2)[0].data, b'A' as u16);
    bus.write32(&(), m::GPIOA_BASE + 0x20, 8 << 8).unwrap();
    bus.write32(&(), m::USART2_BASE + 4, b'B' as u32).unwrap();
    bus.set_now(Tick(300));
    assert!(bus.take_tx_on_pin(PortId::A, 2).is_empty());
    assert!(bus.take_tx_on_pin(PortId::A, 2).is_empty());
}

#[test]
fn fused_and_step_execution_agree_and_sram_code_rechecks_encoding() {
    fn make() -> Stm32f411System {
        let mut sys = Stm32f411System::new(None);
        let mut image = [0xff; 12];
        image[..4].copy_from_slice(&0x2002_0000u32.to_le_bytes());
        image[4..8].copy_from_slice(&0x2000_0001u32.to_le_bytes());
        sys.bus_mut().load_flash(0, &image);
        sys.bus_mut().load_sram(0, &0x2001u16.to_le_bytes());
        sys.reset().unwrap();
        sys.bus_mut().load_sram(0, &0x2001u16.to_le_bytes());
        sys
    }
    let mut stepped = make();
    let mut fused = make();
    assert!(stepped.step_one());
    fused.run_until(Tick(1));
    assert_eq!(stepped.cpu().r[0], fused.cpu().r[0]);
    assert_eq!(stepped.current_tick(), fused.current_tick());
    stepped.bus_mut().load_sram(0, &0x2002u16.to_le_bytes());
    fused.bus_mut().load_sram(0, &0x2002u16.to_le_bytes());
    stepped.cpu_mut().set_pc(m::SRAM_BASE);
    fused.cpu_mut().set_pc(m::SRAM_BASE);
    assert!(stepped.step_one());
    fused.run_until(Tick(2));
    assert_eq!(stepped.cpu().r[0], 2);
    assert_eq!(stepped.cpu().r[0], fused.cpu().r[0]);
}

fn program(words: &[u16]) -> Stm32f411System {
    let mut sys = Stm32f411System::new(None);
    let mut image = vec![0xff; 8 + words.len() * 2];
    image[0..4].copy_from_slice(&0x2002_0000u32.to_le_bytes());
    image[4..8].copy_from_slice(&0x0800_0009u32.to_le_bytes());
    for (i, word) in words.iter().enumerate() {
        image[8 + i * 2..10 + i * 2].copy_from_slice(&word.to_le_bytes());
    }
    sys.bus_mut().load_flash(0, &image);
    sys.reset().unwrap();
    sys
}

#[test]
fn fp_access_and_divide_trap_use_scs_settings() {
    let mut no_fp = program(&[0xee30, 0x0a00]);
    no_fp.set_fault_policy(essiun_core::board::FaultPolicy::HaltBeforeDelivery);
    assert!(!no_fp.step_one());
    assert!(no_fp.halt_reason().unwrap().contains("NoCoprocessor"));
    let mut fp = program(&[0xee30, 0x0a00]);
    fp.cpu_write32(0xe000_ed88, 0x00f0_0000).unwrap();
    fp.cpu_mut().s[0] = 1.5f32.to_bits();
    assert!(fp.step_one());
    assert_eq!(f32::from_bits(fp.cpu().s[0]), 3.0);

    let mut no_trap = program(&[0xfb91, 0xf0f2]); // sdiv r0,r1,r2
    no_trap.cpu_mut().r[1] = 17;
    assert!(no_trap.step_one());
    assert_eq!(no_trap.cpu().r[0], 0);
    let mut trap = program(&[0xfb91, 0xf0f2]);
    trap.set_fault_policy(essiun_core::board::FaultPolicy::HaltBeforeDelivery);
    trap.cpu_mut().r[1] = 17;
    trap.cpu_write32(0xe000_ed14, 0x200 | (1 << 4)).unwrap();
    assert!(!trap.step_one());
    assert!(trap.halt_reason().unwrap().contains("DivideByZero"));
}

#[test]
fn pend_reset_request_and_fault_are_visible() {
    let mut pend = program(&[0x6008]); // str r0,[r1,#0]
    pend.cpu_mut().r[1] = 0xe000_ed04;
    pend.cpu_mut().r[0] = 1 << 28;
    assert!(pend.step_one());
    assert_ne!(pend.snapshot().scs.icsr & (1 << 28), 0);
    let mut fault = program(&[0x6808]); // ldr r0,[r1,#0]
    fault.set_fault_policy(essiun_core::board::FaultPolicy::HaltBeforeDelivery);
    fault.cpu_mut().r[1] = 0x6000_0000;
    assert!(!fault.step_one());
    let reason = fault.halt_reason().unwrap();
    assert!(
        reason.contains("0x60000000") && reason.contains("0x08000008"),
        "{reason}"
    );
    let mut reset = program(&[0x6008]);
    reset.cpu_mut().r[1] = 0xe000_ed0c;
    reset.cpu_mut().r[0] = 0x05fa_0004;
    assert!(reset.step_one());
    assert_eq!(reset.cpu().pc(), 0x0800_0008);
    assert_eq!(reset.current_tick(), Tick(1));
    assert_eq!(reset.executed_instructions(), 1);
}

fn resetting_program() -> Stm32f411System {
    let mut sys = program(&[0x4801, 0x4902, 0x6001, 0xbf00]);
    sys.bus_mut().load_flash(16, &0xe000_ed0cu32.to_le_bytes());
    sys.bus_mut().load_flash(20, &0x05fa_0004u32.to_le_bytes());
    sys
}

#[test]
fn repeated_sysresetreq_reaches_run_limit_and_matches_steps() {
    let mut stepped = resetting_program();
    let mut batched = resetting_program();
    for _ in 0..31 {
        assert!(stepped.step_one());
    }
    batched.run_until(Tick(31));
    assert_eq!(stepped.current_tick(), Tick(31));
    assert_eq!(batched.current_tick(), Tick(31));
    assert_eq!(batched.executed_instructions(), 31);
    assert_eq!(batched.cpu(), stepped.cpu());
    assert_eq!(batched.bus().next_event(), stepped.bus().next_event());
}

#[test]
fn sysresetreq_keeps_undrained_pin_output_and_wire_input() {
    use essiun_stm32f411::{
        gpio::PortId,
        usart::{UsartId, bit, reg},
    };
    let mut words = vec![0xbf00; 40];
    words.push(0x6008);
    let mut sys = program(&words);
    sys.cpu_mut().r[1] = 0xe000_ed0c;
    sys.cpu_mut().r[0] = 0x05fa_0004;
    sys.cpu_write32(m::RCC_BASE + 0x30, 1).unwrap();
    sys.cpu_write32(m::GPIOA_BASE, 0xa800_0020).unwrap();
    sys.cpu_write32(m::GPIOA_BASE + 0x20, 7 << 8).unwrap();
    sys.cpu_write32(m::RCC_BASE + 0x40, 1 << 17).unwrap();
    sys.cpu_write32(m::USART2_BASE + reg::BRR, 1).unwrap();
    sys.cpu_write32(m::USART2_BASE + reg::CR1, bit::CR1_UE | bit::CR1_TE)
        .unwrap();
    sys.cpu_write32(m::USART2_BASE + reg::DR, b'X' as u32)
        .unwrap();
    sys.bus_mut()
        .usart_mut(UsartId::Two)
        .push_rx(0x55, Tick(70));
    for _ in 0..40 {
        assert!(sys.step_one());
    }
    assert!(sys.step_one());
    assert_eq!(sys.current_tick(), Tick(41));
    let frames = sys.bus_mut().take_tx_on_pin(PortId::A, 2);
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].data, b'X' as u16);
    assert_eq!(frames[0].end, Tick(20));
    sys.cpu_write32(m::RCC_BASE + 0x40, 1 << 17).unwrap();
    sys.cpu_write32(m::USART2_BASE + reg::BRR, 1).unwrap();
    sys.cpu_write32(m::USART2_BASE + reg::CR1, bit::CR1_UE | bit::CR1_RE)
        .unwrap();
    sys.bus_mut().set_now(Tick(81));
    assert_eq!(sys.cpu_read32(m::USART2_BASE + reg::DR).unwrap(), 0x55);
}

#[test]
fn halted_run_until_does_not_advance_future_frames() {
    let mut sys = program(&[0xbf30]);
    sys.cpu_write32(0xe000_ed10, 1 << 2).unwrap();
    assert!(!sys.step_one());
    assert_eq!(sys.current_tick(), Tick(1));
    sys.cpu_write32(m::RCC_BASE + 0x30, 1).unwrap();
    sys.cpu_write32(m::GPIOA_BASE, 0xa800_0020).unwrap();
    sys.cpu_write32(m::GPIOA_BASE + 0x20, 7 << 8).unwrap();
    sys.cpu_write32(m::RCC_BASE + 0x40, 1 << 17).unwrap();
    sys.cpu_write32(m::USART2_BASE + 8, 1).unwrap();
    sys.cpu_write32(m::USART2_BASE + 12, 0x2008).unwrap();
    sys.bus_mut().set_now(Tick(0)); // ignored rewind
    sys.cpu_write32(m::USART2_BASE + 4, b'X' as u32).unwrap();
    sys.run_until(Tick(100));
    assert_eq!(sys.current_tick(), Tick(1));
    assert_eq!(sys.bus().next_event(), Some(Tick(11)));
    assert!(
        sys.bus_mut()
            .take_tx_on_pin(essiun_stm32f411::gpio::PortId::A, 2)
            .is_empty()
    );
}

#[test]
fn cpu_firmware_enables_gpio_and_toggles_pa5() {
    use essiun_stm32f411::gpio::{PinDrive, PortId};
    let mut sys = Stm32f411System::new(None);
    let mut image = vec![0xff; 0x60];
    image[..4].copy_from_slice(&0x2002_0000u32.to_le_bytes());
    image[4..8].copy_from_slice(&0x0800_0009u32.to_le_bytes());
    let writes = [
        (m::RCC_BASE + 0x30, 1u32),
        (m::GPIOA_BASE, 0xa800_0400),
        (m::GPIOA_BASE + 0x18, 1 << 5),
        (m::GPIOA_BASE + 0x18, 1 << 21),
    ];
    for (i, (addr, value)) in writes.iter().enumerate() {
        let pc = 8 + i * 6;
        let lit_addr = 0x40 + i * 8;
        let imm0 = (lit_addr - ((pc + 4) & !3)) / 4;
        let imm1 = (lit_addr + 4 - ((pc + 6) & !3)) / 4;
        for (j, insn) in [0x4800 | imm0 as u16, 0x4900 | imm1 as u16, 0x6001]
            .iter()
            .enumerate()
        {
            image[pc + j * 2..pc + j * 2 + 2].copy_from_slice(&insn.to_le_bytes());
        }
        image[lit_addr..lit_addr + 4].copy_from_slice(&addr.to_le_bytes());
        image[lit_addr + 4..lit_addr + 8].copy_from_slice(&value.to_le_bytes());
    }
    image[32..34].copy_from_slice(&0xbf30u16.to_le_bytes());
    sys.bus_mut().load_flash(0, &image);
    sys.reset().unwrap();
    sys.cpu_write32(0xe000_ed10, 1 << 2).unwrap();
    for _ in 0..9 {
        assert!(sys.step_one(), "{:?}", sys.halt_reason());
    }
    assert_eq!(sys.bus().gpio(PortId::A).drive()[5], PinDrive::High);
    for _ in 0..3 {
        assert!(sys.step_one(), "{:?}", sys.halt_reason());
    }
    assert_eq!(sys.bus().gpio(PortId::A).drive()[5], PinDrive::Low);
    assert_eq!(sys.current_tick().0, sys.executed_instructions());
    assert!(!sys.step_one());
    for chunk in [1, 7, 1000, 10_000] {
        let mut batched = Stm32f411System::new(None);
        batched.bus_mut().load_flash(0, &image);
        batched.reset().unwrap();
        batched.cpu_write32(0xe000_ed10, 1 << 2).unwrap();
        while !batched.is_halted() {
            batched.run_until(Tick(batched.current_tick().0 + chunk));
        }
        assert_eq!(batched.current_tick(), sys.current_tick());
        assert_eq!(batched.cpu(), sys.cpu());
        assert_eq!(
            batched.bus().gpio(PortId::A).drive(),
            sys.bus().gpio(PortId::A).drive()
        );
    }
}

#[test]
fn unprivileged_ppb_and_shpr_byte_lanes() {
    use essiun_stm32f411::{cpu_bus::CpuBus, scs::Scs};
    let mut bus = Stm32f411Bus::new(None);
    let mut scs = Scs::new();
    let mut cpu_bus = CpuBus::new(&mut bus, &mut scs, true);
    cpu_bus.write8(&(), 0xe000_ed18, 0xaf).unwrap();
    assert_eq!(cpu_bus.read8(&(), 0xe000_ed18).unwrap(), 0xa0);
    assert_eq!(cpu_bus.read32(&(), 0xe000_ed18).unwrap(), 0xa0);
    assert!(matches!(
        cpu_bus.read8(&(), 0xe000_ed14),
        Err(BusError::Unmapped { .. })
    ));
    let mut unprivileged = CpuBus::new(&mut bus, &mut scs, false);
    assert!(matches!(
        unprivileged.read32(&(), 0xe000_ed00),
        Err(BusError::PrivilegeViolation { .. })
    ));
}

#[test]
fn firmware_sends_hi_on_usart2_pa2_with_exact_ticks() {
    use essiun_stm32f411::gpio::PortId;
    let mut image = vec![0xff; 0x140];
    image[..4].copy_from_slice(&0x2002_0000u32.to_le_bytes());
    image[4..8].copy_from_slice(&0x0800_0009u32.to_le_bytes());
    let settings = [
        (m::RCC_BASE + 0x30, 1u32),
        (m::RCC_BASE + 0x40, 1 << 17),
        (m::GPIOA_BASE, 0xa800_0020),
        (m::GPIOA_BASE + 0x20, 0x700),
        (m::USART2_BASE + 8, 0x8b),
        (m::USART2_BASE + 12, 0x2008),
    ];
    let mut code = Vec::<u16>::new();
    let literal = |reg: u16, offset: usize, code: &mut Vec<u16>| {
        let pc = 8 + code.len() * 2;
        let imm = (offset - ((pc + 4) & !3)) / 4;
        code.push(0x4800 | (reg << 8) | imm as u16);
    };
    for (i, (address, value)) in settings.iter().enumerate() {
        let off = 0x100 + i * 8;
        image[off..off + 4].copy_from_slice(&address.to_le_bytes());
        image[off + 4..off + 8].copy_from_slice(&value.to_le_bytes());
        literal(0, off, &mut code);
        literal(1, off + 4, &mut code);
        code.push(0x6001); // STR r1,[r0]
    }
    image[0x130..0x134].copy_from_slice(&m::USART2_BASE.to_le_bytes());
    literal(0, 0x130, &mut code);
    for byte in b"Hi\r\n" {
        code.push(0x2100 | u16::from(*byte)); // MOVS r1,#byte
        code.extend_from_slice(&[0x6803, 0x061b, 0xd5fc, 0x6041]); // wait TXE; STR r1,[r0,#4]
    }
    code.extend_from_slice(&[0x6803, 0x065b, 0xd5fc, 0xbf30]); // wait TC; WFI
    for (i, word) in code.iter().enumerate() {
        image[8 + i * 2..10 + i * 2].copy_from_slice(&word.to_le_bytes());
    }
    let mut stepped = Stm32f411System::new(None);
    stepped.bus_mut().load_flash(0, &image);
    stepped.reset().unwrap();
    stepped.cpu_write32(0xe000_ed10, 1 << 2).unwrap();
    let mut sys = Stm32f411System::new(None);
    sys.bus_mut().load_flash(0, &image);
    sys.reset().unwrap();
    sys.cpu_write32(0xe000_ed10, 1 << 2).unwrap();
    sys.run_until(Tick(10_000));
    let sr = sys.cpu_read32(m::USART2_BASE).unwrap();
    assert!(
        sys.is_halted(),
        "firmware did not halt pc={:#x} r0={:#x} r3={:#x} sr={:#x} tick={:?}",
        sys.cpu().pc(),
        sys.cpu().r[0],
        sys.cpu().r[3],
        sr,
        sys.current_tick()
    );
    assert!(
        sys.halt_reason().unwrap().contains("SLEEPDEEP"),
        "{:?}",
        sys.halt_reason()
    );
    let frames = sys.bus_mut().take_tx_on_pin(PortId::A, 2);
    assert_eq!(
        frames.iter().map(|f| f.data as u8).collect::<Vec<_>>(),
        b"Hi\r\n"
    );
    assert_eq!(
        frames.iter().map(|f| f.end).collect::<Vec<_>>(),
        [Tick(2797), Tick(4187), Tick(5577), Tick(6967)]
    );
    assert_eq!(sys.current_tick().0, sys.executed_instructions());
    while stepped.step_one() {}
    assert_eq!(stepped.current_tick(), sys.current_tick());
    assert_eq!(stepped.cpu().pc(), sys.cpu().pc());
    assert_eq!(stepped.bus_mut().take_tx_on_pin(PortId::A, 2), frames);
    for chunk in [1, 7, 1000, 10_000] {
        let mut batched = Stm32f411System::new(None);
        batched.bus_mut().load_flash(0, &image);
        batched.reset().unwrap();
        batched.cpu_write32(0xe000_ed10, 1 << 2).unwrap();
        while !batched.is_halted() {
            batched.run_until(Tick(batched.current_tick().0 + chunk));
        }
        assert_eq!(batched.current_tick(), stepped.current_tick());
        assert_eq!(batched.cpu(), stepped.cpu());
        assert_eq!(batched.bus_mut().take_tx_on_pin(PortId::A, 2), frames);
        assert_eq!(
            batched.bus().gpio(PortId::A).drive(),
            stepped.bus().gpio(PortId::A).drive()
        );
    }
}

#[test]
fn wrong_pin_mode_blocks_tx_and_rx_routing() {
    use essiun_stm32f411::gpio::PortId;
    let mut bus = Stm32f411Bus::new(None);
    bus.write32(&(), m::RCC_BASE + 0x30, 1).unwrap();
    bus.write32(&(), m::RCC_BASE + 0x40, 1 << 17).unwrap();
    bus.write32(&(), m::GPIOA_BASE + 0x20, 0x7700).unwrap();
    assert!(!bus.push_rx_on_pin(PortId::A, 3, b'Z' as u16, Tick(0)));
    bus.write32(&(), m::GPIOA_BASE, 0xa800_00a0).unwrap(); // PA2/PA3 alternate function
    assert!(bus.push_rx_on_pin(PortId::A, 3, b'Z' as u16, Tick(0)));
    bus.write32(&(), m::USART2_BASE + 8, 10).unwrap();
    bus.write32(&(), m::USART2_BASE + 12, 0x2008).unwrap();
    bus.set_now(Tick(100));
    bus.write32(&(), m::GPIOA_BASE, 0xa800_0090).unwrap(); // PA2 ordinary output
    bus.write32(&(), m::USART2_BASE + 4, b'A' as u32).unwrap();
    bus.set_now(Tick(200));
    assert!(bus.take_tx_on_pin(PortId::A, 2).is_empty());
    assert!(bus.take_tx_on_pin(PortId::A, 2).is_empty());
}

#[test]
fn frame_due_at_halt_tick_is_kept_when_run_until_is_called_again() {
    use essiun_stm32f411::gpio::PortId;
    let mut insns = vec![0xbf00; 19];
    insns.push(0xbf30);
    let mut sys = program(&insns);
    sys.cpu_write32(0xe000_ed10, 1 << 2).unwrap();
    sys.cpu_write32(m::RCC_BASE + 0x30, 1).unwrap();
    sys.cpu_write32(m::GPIOA_BASE, 0xa800_0020).unwrap();
    sys.cpu_write32(m::GPIOA_BASE + 0x20, 7 << 8).unwrap();
    sys.cpu_write32(m::RCC_BASE + 0x40, 1 << 17).unwrap();
    sys.cpu_write32(m::USART2_BASE + 8, 1).unwrap();
    sys.cpu_write32(m::USART2_BASE + 12, 0x2008).unwrap();
    sys.cpu_write32(m::USART2_BASE + 4, b'Q' as u32).unwrap();
    sys.run_until(Tick(100));
    assert_eq!(sys.current_tick(), Tick(20));
    assert!(sys.is_halted());
    sys.run_until(Tick(200));
    assert_eq!(sys.current_tick(), Tick(20));
    assert_eq!(sys.bus_mut().take_tx_on_pin(PortId::A, 2)[0].end, Tick(20));
}

fn configured_usart_program(words: &[u16]) -> Stm32f411System {
    let mut sys = program(words);
    sys.cpu_write32(0xe000_ed10, 1 << 2).unwrap();
    sys.cpu_write32(m::RCC_BASE + 0x30, 1).unwrap();
    sys.cpu_write32(m::GPIOA_BASE, 0xa800_0020).unwrap();
    sys.cpu_write32(m::GPIOA_BASE + 0x20, 7 << 8).unwrap();
    sys.cpu_write32(m::RCC_BASE + 0x40, 1 << 17).unwrap();
    sys.cpu_write32(m::USART2_BASE + 8, 1).unwrap();
    sys.cpu_write32(m::USART2_BASE + 12, 0x2008).unwrap();
    sys
}

#[test]
fn txe_and_tc_polling_match_step_one_with_queued_frames() {
    use essiun_stm32f411::gpio::PortId;
    // r2 = USART2; poll TXE before each DR write, then poll TC.
    let words = [
        0x6810, 0x0600, 0xd5fc, 0x6051, // first byte
        0x2159, 0x6810, 0x0600, 0xd5fc, 0x6051, // second byte
        0x6810, 0x0640, 0xd5fc, 0xbf30, // TC then WFI
    ];
    let make = || {
        let mut sys = configured_usart_program(&words);
        sys.cpu_mut().r[1] = u32::from(b'X');
        sys.cpu_mut().r[2] = m::USART2_BASE;
        sys
    };
    let mut stepped = make();
    while stepped.step_one() {}
    let frames = stepped.bus_mut().take_tx_on_pin(PortId::A, 2);
    assert_eq!(
        frames.iter().map(|f| f.data).collect::<Vec<_>>(),
        [b'X' as u16, b'Y' as u16]
    );
    assert_eq!(frames[1].end.0 - frames[0].end.0, 10);
    for chunk in [1, 7, 10, 11, 100] {
        let mut batched = make();
        while !batched.is_halted() {
            batched.run_until(Tick(batched.current_tick().0 + chunk));
        }
        assert_eq!(batched.current_tick(), stepped.current_tick());
        assert_eq!(batched.cpu(), stepped.cpu());
        assert_eq!(batched.bus_mut().take_tx_on_pin(PortId::A, 2), frames);
    }
}

#[test]
fn serial_frame_due_exactly_at_batch_limit_is_routed() {
    use essiun_stm32f411::gpio::PortId;
    let make = || {
        let mut sys = configured_usart_program(&[0xbf00; 20]);
        sys.cpu_write32(m::USART2_BASE + 4, u32::from(b'Q'))
            .unwrap();
        sys
    };
    let mut stepped = make();
    for _ in 0..10 {
        assert!(stepped.step_one());
    }
    let mut batched = make();
    batched.run_until(Tick(10));
    assert_eq!(batched.current_tick(), Tick(10));
    assert_eq!(batched.cpu(), stepped.cpu());
    assert_eq!(batched.bus().next_event(), stepped.bus().next_event());
    assert_eq!(
        batched.bus_mut().take_tx_on_pin(PortId::A, 2),
        stepped.bus_mut().take_tx_on_pin(PortId::A, 2)
    );
}

#[test]
fn unsupported_exception_and_debug_instructions_halt() {
    for (insn, reason) in [(0xdf01, "SvcCall"), (0xbe01, "Breakpoint")] {
        let mut sys = program(&[insn]);
        sys.set_fault_policy(essiun_core::board::FaultPolicy::HaltBeforeDelivery);
        assert!(!sys.step_one());
        assert!(
            sys.halt_reason().unwrap().contains(reason),
            "{:?}",
            sys.halt_reason()
        );
    }
}

#[test]
fn scs_identity_and_unimplemented_system_blocks() {
    let mut sys = Stm32f411System::new(None);
    for (address, expected) in [
        (0xe000_e008, 0),
        (0xe000_ed04, 0x800),
        (0xe000_ed00, 0x410f_c241),
        (0xe000_ed40, 0x30),
        (0xe000_ed44, 0x200),
        (0xe000_ed48, 0x0010_0000),
        (0xe000_ed4c, 0),
        (0xe000_ed50, 0x0010_0030),
        (0xe000_ed54, 0),
        (0xe000_ed58, 0x0100_0000),
        (0xe000_ed5c, 0),
        (0xe000_ed60, 0x0110_1110),
        (0xe000_ed64, 0x0211_2000),
        (0xe000_ed68, 0x2123_2231),
        (0xe000_ed6c, 0x0111_1131),
        (0xe000_ed70, 0x0131_0132),
        (0xe000_ef40, 0x1011_0021),
        (0xe000_ef44, 0x1100_0011),
        (0xe000_ef34, 0xc000_0000),
    ] {
        assert_eq!(sys.cpu_read32(address), Ok(expected), "{address:#x}");
    }
    for address in [0xe000_ed90, 0xe000_edf0, 0xe000_ed7c, 0xe000_ed80] {
        assert!(
            matches!(sys.cpu_read32(address), Err(BusError::Unmapped { .. })),
            "{address:#x}"
        );
    }
    assert_eq!(sys.sys_clk_hz(), 16_000_000);
}

#[test]
fn reset_masks_initial_stack_pointer_low_bits() {
    let mut sys = program(&[0xbf00]);
    sys.bus_mut().load_flash(0, &0x2001_ffffu32.to_le_bytes());
    sys.reset().unwrap();
    assert_eq!(sys.cpu().sp_main(), 0x2001_fffc);
}

#[test]
fn architectural_sysreg_reads_bypass_ppb_privilege() {
    use essiun_stm32f411::{cpu_bus::CpuBus, scs::Scs};
    let mut bus = Stm32f411Bus::new(None);
    let mut scs = Scs::new();
    scs.write(0xe000_ed88, 0x00f0_0000).unwrap();
    scs.write(0xe000_ed14, 0x210).unwrap();
    let mut cpu_bus = CpuBus::new(&mut bus, &mut scs, false);
    for (address, value) in [
        (0xe000_ed88, 0x00f0_0000),
        (0xe000_ed14, 0x210),
        (0xe000_ef34, 0xc000_0000),
        (0xe000_ef38, 0),
        (0xe000_ef3c, 0),
    ] {
        assert_eq!(cpu_bus.read_sysreg32(&(), address), Ok(value));
    }
    assert!(matches!(
        cpu_bus.read32(&(), 0xe000_ed88),
        Err(BusError::PrivilegeViolation { .. })
    ));
}

#[test]
fn unprivileged_fp_and_divide_obey_system_registers() {
    for fused in [false, true] {
        let mut fp = program(&[0xf380, 0x8814, 0xee30, 0x0a00]); // msr CONTROL,r0; vadd.f32
        fp.cpu_mut().r[0] = 1;
        fp.cpu_mut().s[0] = 1.5f32.to_bits();
        fp.cpu_write32(0xe000_ed88, 0x00f0_0000).unwrap();
        if fused {
            fp.run_until(Tick(2));
        } else {
            assert!(fp.step_one(), "{:?}", fp.halt_reason());
            assert!(fp.step_one(), "{:?}", fp.halt_reason());
        }
        assert!(!fp.is_halted(), "{:?}", fp.halt_reason());
        assert_eq!(f32::from_bits(fp.cpu().s[0]), 3.0);
        for trap in [false, true] {
            let mut div = program(&[0xf380, 0x8814, 0xfb91, 0xf0f2]);
            div.set_fault_policy(essiun_core::board::FaultPolicy::HaltBeforeDelivery);
            div.cpu_mut().r[0] = 1;
            div.cpu_mut().r[1] = 17;
            if trap {
                div.cpu_write32(0xe000_ed14, 0x210).unwrap();
            }
            if fused {
                div.run_until(Tick(2));
            } else {
                div.step_one();
                div.step_one();
            }
            assert_eq!(div.is_halted(), trap);
            if trap {
                assert!(div.halt_reason().unwrap().contains("DivideByZero"));
            } else {
                assert_eq!(div.cpu().r[0], 0);
            }
        }
    }
}

#[test]
fn unprivileged_unaligned_sram_traps_but_explicit_ppb_read_is_denied() {
    for fused in [false, true] {
        let mut unaligned = program(&[0xf380, 0x8814, 0x6808]);
        unaligned.set_fault_policy(essiun_core::board::FaultPolicy::HaltBeforeDelivery);
        unaligned.cpu_mut().r[0] = 1;
        unaligned.cpu_mut().r[1] = m::SRAM_BASE + 1;
        unaligned.cpu_write32(0xe000_ed14, 0x208).unwrap();
        if fused {
            unaligned.run_until(Tick(2));
        } else {
            unaligned.step_one();
            unaligned.step_one();
        }
        assert!(
            unaligned.halt_reason().unwrap().contains("Alignment"),
            "{:?}",
            unaligned.halt_reason()
        );
        let mut ppb = program(&[0xf380, 0x8814, 0x6808]);
        ppb.set_fault_policy(essiun_core::board::FaultPolicy::HaltBeforeDelivery);
        ppb.cpu_mut().r[0] = 1;
        ppb.cpu_mut().r[1] = 0xe000_ed88;
        if fused {
            ppb.run_until(Tick(2));
        } else {
            ppb.step_one();
            ppb.step_one();
        }
        assert!(ppb.halt_reason().unwrap().contains("PrivilegeViolation"));
    }
}

#[test]
fn device_unaligned_loads_and_stores_fault_before_side_effects() {
    use essiun_stm32f411::{cpu_bus::CpuBus, scs::Scs};
    let mut bus = Stm32f411Bus::new(None);
    bus.write32(&(), m::RCC_BASE + 0x40, 1 << 17).unwrap();
    let mut scs = Scs::new();
    let cpu_bus = CpuBus::new(&mut bus, &mut scs, true);
    for width in [
        essiun_core::bus::AccessWidth::HalfWord,
        essiun_core::bus::AccessWidth::Word,
    ] {
        for kind in [
            essiun_core::bus::BusAccessKind::Read,
            essiun_core::bus::BusAccessKind::Write,
        ] {
            assert!(matches!(
                cpu_bus.probe(&(), m::USART2_BASE + 5, width, kind),
                Err(BusError::Alignment { .. })
            ));
        }
    }
}

#[test]
fn unaligned_device_instructions_fault_in_both_loops() {
    use essiun_stm32f411::usart::{UsartId, bit, reg};
    for fused in [false, true] {
        for (insn, address) in [
            (0x6808, m::USART2_BASE + 5),
            (0x6008, m::USART2_BASE + 5),
            (0x8808, m::USART2_BASE + 5),
            (0x8008, m::USART2_BASE + 5),
        ] {
            let mut sys = program(&[insn]);
            sys.set_fault_policy(essiun_core::board::FaultPolicy::HaltBeforeDelivery);
            sys.cpu_write32(m::RCC_BASE + 0x40, 1 << 17).unwrap();
            sys.cpu_write32(m::USART2_BASE + reg::CR1, bit::CR1_UE | bit::CR1_RE)
                .unwrap();
            sys.bus_mut()
                .usart_mut(UsartId::Two)
                .inject_rx(0x55, Tick(0));
            sys.cpu_mut().r[1] = address;
            if fused {
                sys.run_until(Tick(1));
            } else {
                sys.step_one();
            }
            assert!(
                sys.halt_reason().is_some_and(|r| r.contains("Alignment")),
                "{insn:#x}: {:?}",
                sys.halt_reason()
            );
            assert_ne!(
                sys.cpu_read32(m::USART2_BASE + reg::SR).unwrap() & bit::SR_RXNE,
                0
            );
            assert_eq!(sys.cpu_read32(m::USART2_BASE + reg::BRR), Ok(0));
            assert_eq!(
                sys.cpu_read32(m::USART2_BASE + reg::CR1),
                Ok(bit::CR1_UE | bit::CR1_RE)
            );
        }
    }
}

#[test]
fn unaligned_normal_memory_loads_work_when_trap_is_clear() {
    for address in [m::SRAM_BASE + 1, m::FLASH_BASE + 0x21] {
        for fused in [false, true] {
            let mut sys = program(&[0x6808]);
            if (m::SRAM_BASE..m::SRAM_BASE + m::SRAM_SIZE).contains(&address) {
                sys.bus_mut().load_sram(1, &[1, 2, 3, 4]);
            } else {
                sys.bus_mut().load_flash(0x21, &[1, 2, 3, 4]);
            }
            sys.cpu_mut().r[1] = address;
            if fused {
                sys.run_until(Tick(1));
            } else {
                sys.step_one();
            }
            assert_eq!(sys.cpu().r[0], 0x0403_0201);
            assert!(!sys.is_halted());
        }
    }
}

#[test]
fn fpccr_change_between_fp_instructions_matches_steps() {
    fn make() -> Stm32f411System {
        let mut sys = program(&[0xee30, 0x0a00, 0x6008, 0xee30, 0x0a00]);
        sys.cpu_write32(0xe000_ed88, 0x00f0_0000).unwrap();
        sys.cpu_write32(0xe000_ef38, m::SRAM_BASE + 0x100).unwrap();
        sys.cpu_mut().r[1] = 0xe000_ef34;
        sys.cpu_mut().r[0] = 1; // LSPACT
        sys.cpu_mut().s[0] = 1.0f32.to_bits();
        sys
    }
    let mut stepped = make();
    let mut fused = make();
    for _ in 0..3 {
        stepped.step_one();
    }
    fused.run_until(Tick(3));
    assert_eq!(fused.halt_reason(), stepped.halt_reason());
    assert_eq!(fused.cpu(), stepped.cpu());
    assert_eq!(
        fused.cpu_read32(0xe000_ef34),
        stepped.cpu_read32(0xe000_ef34)
    );
    assert_eq!(
        fused.peek(m::SRAM_BASE + 0x100, 4),
        stepped.peek(m::SRAM_BASE + 0x100, 4)
    );
    assert_eq!(stepped.cpu_read32(0xe000_ef34), Ok(0));
    assert_eq!(
        stepped.peek(m::SRAM_BASE + 0x100, 4),
        Some(2.0f32.to_bits())
    );
}

#[test]
fn cpacr_revocation_ends_fused_fp_batch() {
    for fused in [false, true] {
        let mut sys = program(&[0xee30, 0x0a00, 0x6008, 0xee30, 0x0a00]);
        sys.set_fault_policy(essiun_core::board::FaultPolicy::HaltBeforeDelivery);
        sys.cpu_write32(0xe000_ed88, 0x00f0_0000).unwrap();
        sys.cpu_mut().r[1] = 0xe000_ed88;
        sys.cpu_mut().r[0] = 0;
        sys.cpu_mut().s[0] = 1.0f32.to_bits();
        if fused {
            sys.run_until(Tick(3));
        } else {
            for _ in 0..3 {
                sys.step_one();
            }
        }
        assert!(
            sys.halt_reason()
                .is_some_and(|r| r.contains("NoCoprocessor")),
            "{:?}",
            sys.halt_reason()
        );
        assert_eq!(sys.cpu().s[0], 2.0f32.to_bits());
    }
}

#[test]
fn sysresetreq_clears_fp_batch_fact_before_reboot() {
    fn make() -> Stm32f411System {
        let mut sys = program(&[0xee30, 0x0a00, 0x6008]);
        sys.set_fault_policy(essiun_core::board::FaultPolicy::HaltBeforeDelivery);
        sys.cpu_write32(0xe000_ed88, 0x00f0_0000).unwrap();
        sys.cpu_mut().r[0] = 0x05fa_0004;
        sys.cpu_mut().r[1] = 0xe000_ed0c;
        sys
    }
    let mut stepped = make();
    let mut fused = make();
    for _ in 0..3 {
        stepped.step_one();
    }
    fused.run_until(Tick(3));
    assert_eq!(stepped.halt_reason(), fused.halt_reason());
    assert!(stepped.halt_reason().unwrap().contains("NoCoprocessor"));
    assert_eq!(stepped.cpu(), fused.cpu());
}

#[test]
fn byte_bitband_write_does_not_write_neighboring_usart_dr_lane() {
    use essiun_stm32f411::{
        cpu_bus::CpuBus,
        scs::Scs,
        usart::{UsartId, bit, reg},
    };
    let mut bus = Stm32f411Bus::new(None);
    bus.write32(&(), m::RCC_BASE + 0x40, 1 << 17).unwrap();
    bus.write32(&(), m::USART2_BASE + reg::BRR, 16).unwrap();
    bus.write32(
        &(),
        m::USART2_BASE + reg::CR1,
        bit::CR1_UE | bit::CR1_TE | bit::CR1_RE,
    )
    .unwrap();
    bus.set_now(Tick(1000));
    bus.usart_mut(UsartId::Two).take_tx();
    bus.usart_mut(UsartId::Two).inject_rx(0x55, Tick(1000));
    let mut scs = Scs::new();
    let mut cpu_bus = CpuBus::new(&mut bus, &mut scs, true);
    let alias = 0x4200_0000 + ((m::USART2_BASE + reg::DR + 1 - 0x4000_0000) * 32) + 7 * 4;
    cpu_bus.write8(&(), alias, 1).unwrap();
    cpu_bus.bus.set_now(Tick(2000));
    assert!(cpu_bus.bus.usart_mut(UsartId::Two).take_tx().is_empty());
}

#[test]
fn reset_keeps_flash_and_clears_cpu_scs_and_peripherals() {
    let mut sys = program(&[0x2005]);
    sys.cpu_write32(0xe000_ed88, 0x00f0_0000).unwrap();
    sys.cpu_write32(m::RCC_BASE + 0x30, 1).unwrap();
    sys.cpu_write32(m::GPIOA_BASE + 0x14, 0x20).unwrap();
    assert!(sys.step_one());
    sys.reset().unwrap();
    assert_eq!(sys.current_tick(), Tick(1));
    assert_eq!(sys.executed_instructions(), 1);
    assert_eq!(sys.cpu().pc(), 0x0800_0008);
    assert_eq!(sys.cpu().r[0], 0);
    assert_eq!(sys.cpu_read32(0xe000_ed88).unwrap(), 0);
    assert_eq!(sys.cpu_read32(m::RCC_BASE + 0x30).unwrap(), 0);
    assert_eq!(sys.peek(0x0800_0008, 2), Some(0x2005));
    assert_eq!(sys.peek(m::GPIOA_BASE, 4), None);
}

#[test]
fn bitband_subword_aliases_select_one_bit() {
    use essiun_stm32f411::{cpu_bus::CpuBus, scs::Scs};
    let mut bus = Stm32f411Bus::new(None);
    let mut scs = Scs::new();
    let mut cpu_bus = CpuBus::new(&mut bus, &mut scs, true);
    for width in [1, 2, 4] {
        cpu_bus.write32(&(), m::SRAM_BASE, 0).unwrap();
        match width {
            1 => cpu_bus.write8(&(), 0x2200_000d, 3).unwrap(),
            2 => cpu_bus.write16(&(), 0x2200_000e, 3).unwrap(),
            _ => cpu_bus.write32(&(), 0x2200_000c, 3).unwrap(),
        }
        assert_eq!(cpu_bus.read32(&(), m::SRAM_BASE).unwrap(), 8);
        assert_eq!(cpu_bus.read8(&(), 0x2200_000f).unwrap(), 1);
        assert_eq!(cpu_bus.read16(&(), 0x2200_000e).unwrap(), 1);
        cpu_bus.write8(&(), 0x2200_000c, 2).unwrap();
        assert_eq!(cpu_bus.read32(&(), m::SRAM_BASE).unwrap(), 0);
    }
}
