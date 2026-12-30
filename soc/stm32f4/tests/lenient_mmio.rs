//! Opt-in lenient MMIO on STM32F411: real device peripheral blocks that the
//! model does not decode act as plain registers, while bus holes keep faulting.

use mimop_core::{
    board::{FaultPolicy, MmioPolicy},
    bus::{AccessWidth, BusAccessKind, BusAccessor, BusError},
    time::Tick,
};
use mimop_stm32f4::{
    f411::silicon_map, memory_map as m, rcc::reg as rcc_reg, system::Stm32f411System,
};

const PC: u32 = m::FLASH_BASE + 0x40;
/// A real APB1 peripheral with no register model in `Stm32f411Bus`.
const I2S2_EXT: u32 = 0x4000_3400;
const I2S2_SR: u32 = I2S2_EXT + 8;
/// Another unmodelled peripheral, to check warning order across blocks.
const I2S3_EXT: u32 = 0x4000_4000;
/// Gap after USART2: RM0383 Table 1 assigns no peripheral here.
const HOLE: u32 = 0x4000_4800;
const I2S2_EXT_BIT5_ALIAS: u32 = 0x4200_0000 + (I2S2_EXT - 0x4000_0000) * 32 + 5 * 4;
const HOLE_BIT5_ALIAS: u32 = 0x4200_0000 + (HOLE - 0x4000_0000) * 32 + 5 * 4;
const DMA_STREAM0: u32 = m::DMA2_BASE + 0x10;
const SRAM_SCRATCH: u32 = m::SRAM_BASE + 0x1000;

const STR: u16 = 0x6008;
const LDR: u16 = 0x6808;
const STRB: u16 = 0x7008;
const LDRB: u16 = 0x7808;
const STRH: u16 = 0x8008;
const LDRH: u16 = 0x8808;
/// `stm.w r1!, {r2, r3}` / `ldm.w r1, {r2, r3}`.
const STM: [u16; 2] = [0xe881, 0x000c];
const LDM: [u16; 2] = [0xe891, 0x000c];

fn system(policy: MmioPolicy) -> Stm32f411System {
    let mut sys = Stm32f411System::new(None);
    let mut image = [0xff; 0x80];
    image[..4].copy_from_slice(&0x2002_0000u32.to_le_bytes());
    image[4..8].copy_from_slice(&(PC + 1).to_le_bytes());
    for vector in [3, 5] {
        image[vector * 4..vector * 4 + 4].copy_from_slice(&(m::FLASH_BASE + 0x51).to_le_bytes());
    }
    image[0x50..0x52].copy_from_slice(&0xe7feu16.to_le_bytes());
    sys.bus_mut().load_flash(0, &image);
    sys.reset().unwrap();
    sys.set_mmio_policy(policy);
    sys
}

fn load_instruction(sys: &mut Stm32f411System, instruction: u16) {
    sys.bus_mut().load_flash(0x40, &instruction.to_le_bytes());
    sys.cpu_mut().set_pc(PC);
}

fn exec0(sys: &mut Stm32f411System, instruction: u16) {
    load_instruction(sys, instruction);
    sys.step_one();
    assert!(
        !sys.is_halted(),
        "instruction {instruction:#06x} halted: {:?}",
        sys.halt_reason()
    );
}

fn exec_thumb2(sys: &mut Stm32f411System, instruction: [u16; 2]) {
    let bytes: Vec<u8> = instruction.iter().flat_map(|hw| hw.to_le_bytes()).collect();
    sys.bus_mut().load_flash(0x40, &bytes);
    sys.cpu_mut().set_pc(PC);
    sys.step_one();
    assert!(
        !sys.is_halted(),
        "instruction {instruction:?} halted: {:?}",
        sys.halt_reason()
    );
}

fn write32(sys: &mut Stm32f411System, address: u32, value: u32) {
    sys.cpu_mut().r[0] = value;
    sys.cpu_mut().r[1] = address;
    exec0(sys, STR);
}

fn read32(sys: &mut Stm32f411System, address: u32) -> u32 {
    sys.cpu_mut().r[1] = address;
    exec0(sys, LDR);
    sys.cpu().r[0]
}

#[test]
fn host_cpu_view_accesses_values_without_recording_warnings() {
    let mut sys = system(MmioPolicy::Lenient);
    assert_eq!(sys.cpu_write32(I2S2_EXT, 0x1234_5678), Ok(()));
    assert_eq!(sys.cpu_read32(I2S2_EXT), Ok(0x1234_5678));
    assert!(sys.lenient_mmio_warnings().is_empty());
    write32(&mut sys, I2S2_EXT + 4, 0xaabb_ccdd);
    assert_eq!(sys.lenient_mmio_warnings().len(), 1);
}

fn write8(sys: &mut Stm32f411System, address: u32, value: u8) {
    sys.cpu_mut().r[0] = u32::from(value);
    sys.cpu_mut().r[1] = address;
    exec0(sys, STRB);
}

fn read8(sys: &mut Stm32f411System, address: u32) -> u8 {
    sys.cpu_mut().r[1] = address;
    exec0(sys, LDRB);
    sys.cpu().r[0] as u8
}

fn write16(sys: &mut Stm32f411System, address: u32, value: u16) {
    sys.cpu_mut().r[0] = u32::from(value);
    sys.cpu_mut().r[1] = address;
    exec0(sys, STRH);
}

fn read16(sys: &mut Stm32f411System, address: u32) -> u16 {
    sys.cpu_mut().r[1] = address;
    exec0(sys, LDRH);
    sys.cpu().r[0] as u16
}

fn bus_write(sys: &mut Stm32f411System, address: u32, value: u32) {
    sys.bus_mut().write32(&(), address, value).unwrap();
}

fn bus_read(sys: &mut Stm32f411System, address: u32) -> u32 {
    sys.bus_mut().read32(&(), address).unwrap()
}

#[test]
fn strict_is_the_default_and_unmodelled_slave_access_halts_as_before() {
    let mut sys = system(MmioPolicy::Strict);
    assert_eq!(sys.mmio_policy(), MmioPolicy::Strict);
    assert!(sys.lenient_mmio_warnings().is_empty());

    sys.cpu_mut().r[1] = I2S2_EXT;
    load_instruction(&mut sys, LDR);
    assert!(!sys.step_one());

    assert_eq!(
        sys.halt_reason(),
        Some("unmodelled silicon address 0x40003400 at PC 0x08000040")
    );
    assert!(sys.lenient_mmio_warnings().is_empty());
}

#[test]
fn lenient_registers_merge_byte_and_halfword_lanes() {
    let mut sys = system(MmioPolicy::Lenient);
    assert_eq!(sys.mmio_policy(), MmioPolicy::Lenient);

    write32(&mut sys, I2S2_EXT, 0x1122_3344);
    assert_eq!(read32(&mut sys, I2S2_EXT), 0x1122_3344);

    write8(&mut sys, I2S2_EXT + 1, 0xaa);
    assert_eq!(read32(&mut sys, I2S2_EXT), 0x1122_aa44);
    write16(&mut sys, I2S2_EXT + 2, 0xbbcc);
    assert_eq!(read32(&mut sys, I2S2_EXT), 0xbbcc_aa44);
    assert_eq!(read8(&mut sys, I2S2_EXT + 1), 0xaa);
    assert_eq!(read16(&mut sys, I2S2_EXT), 0xaa44);

    assert!(!sys.is_halted());
    assert_eq!(sys.lenient_mmio_warnings().len(), 1);
}

#[test]
fn warnings_keep_the_first_access_and_are_recorded_once_per_register() {
    let mut sys = system(MmioPolicy::Lenient);
    write8(&mut sys, I2S2_EXT + 1, 0xa5);
    assert_eq!(read32(&mut sys, I2S2_EXT), 0x0000_a500);
    write16(&mut sys, I2S2_EXT + 2, 0xbbcc);
    write32(&mut sys, I2S2_EXT + 4, 7);
    write32(&mut sys, I2S3_EXT, 3);
    read32(&mut sys, I2S3_EXT);

    let warnings = sys.lenient_mmio_warnings();
    assert_eq!(warnings.len(), 3);
    assert_eq!(
        warnings[0],
        "lenient MMIO: unmodelled register 0x40003400 in I2S2ext (0x40003400) treated as a plain register; first access: write8 at 0x40003401, tick 0, pc 0x08000040"
    );
    assert_eq!(
        warnings[1],
        "lenient MMIO: unmodelled register 0x40003404 in I2S2ext (0x40003400) treated as a plain register; first access: write32 at 0x40003404, tick 3, pc 0x08000040"
    );
    assert!(warnings[2].contains("register 0x40004000 in I2S3ext (0x40004000)"));
    assert!(warnings[2].ends_with("first access: write32 at 0x40004000, tick 4, pc 0x08000040"));
}

#[test]
fn peripheral_bit_band_alias_updates_one_bit_and_records_cpu_address() {
    let mut sys = system(MmioPolicy::Lenient);
    assert!(silicon_map::unmodelled_slave(I2S2_EXT));

    write32(&mut sys, I2S2_EXT_BIT5_ALIAS, 1);
    assert_eq!(read32(&mut sys, I2S2_EXT), 1 << 5);
    assert_eq!(read32(&mut sys, I2S2_EXT_BIT5_ALIAS), 1);
    assert_eq!(
        sys.lenient_mmio_warnings(),
        [format!(
            "lenient MMIO: unmodelled register 0x40003400 in I2S2ext (0x40003400) treated as a plain register; first access: write32 at {I2S2_EXT_BIT5_ALIAS:#010x}, tick 0, pc 0x08000040"
        )]
    );

    write32(&mut sys, I2S2_EXT, 0xa5a5_5a5a | (1 << 5));
    write32(&mut sys, I2S2_EXT_BIT5_ALIAS, 0);
    assert_eq!(read32(&mut sys, I2S2_EXT), 0xa5a5_5a5a & !(1 << 5));
    assert_eq!(read32(&mut sys, I2S2_EXT_BIT5_ALIAS), 0);
    assert_eq!(sys.lenient_mmio_warnings().len(), 1);

    use mimop_core::state::SaveState;
    let bytes = sys.save_state().unwrap();
    let warnings = sys.lenient_mmio_warnings();
    let mut restored = system(MmioPolicy::Strict);
    restored.restore_state(&bytes).unwrap();
    assert_eq!(restored.save_state().unwrap(), bytes);
    assert_eq!(restored.lenient_mmio_warnings(), warnings);
}

#[test]
fn peripheral_bit_band_alias_of_a_hole_still_halts() {
    for policy in [MmioPolicy::Strict, MmioPolicy::Lenient] {
        let mut sys = system(policy);
        sys.set_fault_policy(FaultPolicy::HaltBeforeDelivery);
        sys.cpu_mut().r[1] = HOLE_BIT5_ALIAS;
        load_instruction(&mut sys, LDR);
        assert!(!sys.step_one(), "{policy:?}");
        assert!(
            sys.halt_reason().unwrap().contains("Unmapped"),
            "{policy:?}: {:?}",
            sys.halt_reason()
        );
        assert!(sys.lenient_mmio_warnings().is_empty());
    }
}

#[test]
fn lenient_mode_leaves_unpopulated_holes_to_the_existing_fault_policy() {
    let mut delivered = system(MmioPolicy::Lenient);
    delivered.cpu_write32(0xe000_ed24, 1 << 17).unwrap();
    delivered.cpu_mut().r[1] = HOLE;
    load_instruction(&mut delivered, LDR);
    assert!(delivered.step_one(), "{:?}", delivered.halt_reason());
    assert_eq!(delivered.snapshot().scs.icsr & 0x1ff, 5);
    assert_eq!(
        delivered.snapshot().scs.cfsr & (1 << 15 | 1 << 9),
        1 << 15 | 1 << 9
    );
    assert_eq!(delivered.snapshot().scs.bfar, HOLE);
    assert!(delivered.lenient_mmio_warnings().is_empty());

    for policy in [MmioPolicy::Strict, MmioPolicy::Lenient] {
        let mut halted = system(policy);
        halted.set_fault_policy(FaultPolicy::HaltBeforeDelivery);
        halted.cpu_mut().r[1] = HOLE;
        load_instruction(&mut halted, LDR);
        assert!(!halted.step_one(), "{policy:?}");
        assert!(
            halted.halt_reason().unwrap().contains("Unmapped"),
            "{policy:?}: {:?}",
            halted.halt_reason()
        );
        assert!(halted.lenient_mmio_warnings().is_empty(), "{policy:?}");
    }
}

#[test]
fn only_real_device_peripheral_windows_are_lenient_candidates() {
    for address in [I2S2_EXT, I2S3_EXT, 0x4000_2800, 0x5003_ffff] {
        assert!(silicon_map::unmodelled_slave(address), "{address:#010x}");
    }
    for address in [
        HOLE,
        0x5000_1000,
        0x4002_6800,
        0x5004_0000,
        0x0808_0000,
        0x1fff_0000,
        0x1fff_c000,
        0xe000_0000,
        0xe004_2000,
        0x6000_0000,
    ] {
        assert!(!silicon_map::unmodelled_slave(address), "{address:#010x}");
    }
}

#[test]
fn multiword_access_uses_the_lenient_probe_path_and_alignment_still_faults() {
    let mut sys = system(MmioPolicy::Lenient);
    assert_eq!(
        sys.bus()
            .probe(&(), I2S2_EXT, AccessWidth::Word, BusAccessKind::Write,),
        Err(BusError::Unmapped { address: I2S2_EXT })
    );
    assert!(sys.lenient_mmio_warnings().is_empty());

    sys.cpu_mut().r[1] = I2S2_EXT;
    sys.cpu_mut().r[2] = 0x1234_5678;
    sys.cpu_mut().r[3] = 0xaabb_ccdd;
    exec_thumb2(&mut sys, STM);
    assert_eq!(read32(&mut sys, I2S2_EXT), 0x1234_5678);
    assert_eq!(read32(&mut sys, I2S2_EXT + 4), 0xaabb_ccdd);

    sys.cpu_mut().r[1] = I2S2_EXT;
    sys.cpu_mut().r[2] = 0;
    sys.cpu_mut().r[3] = 0;
    exec_thumb2(&mut sys, LDM);
    assert_eq!(sys.cpu().r[2], 0x1234_5678);
    assert_eq!(sys.cpu().r[3], 0xaabb_ccdd);

    let alignment = BusError::Alignment {
        address: I2S2_EXT + 2,
        width: AccessWidth::Word,
    };
    assert_eq!(
        sys.bus_mut().read32(&(), I2S2_EXT + 2),
        Err(alignment.clone())
    );
    assert_eq!(
        sys.bus()
            .probe(&(), I2S2_EXT + 2, AccessWidth::Word, BusAccessKind::Read,),
        Err(alignment)
    );
}

#[test]
fn dma_to_and_from_an_unmodelled_slave_stays_strict() {
    for unmodelled_source in [true, false] {
        let mut sys = system(MmioPolicy::Lenient);
        write32(&mut sys, I2S2_EXT, 0xdead_beef);
        bus_write(&mut sys, m::RCC_BASE + rcc_reg::AHB1ENR, 1 << 22);
        bus_write(&mut sys, SRAM_SCRATCH, 0x1234_5678);
        let (peripheral, memory) = if unmodelled_source {
            (I2S2_EXT, SRAM_SCRATCH)
        } else {
            (SRAM_SCRATCH, I2S2_EXT)
        };
        bus_write(&mut sys, DMA_STREAM0 + 4, 1);
        bus_write(&mut sys, DMA_STREAM0 + 8, peripheral);
        bus_write(&mut sys, DMA_STREAM0 + 12, memory);
        bus_write(&mut sys, DMA_STREAM0, 2 << 6 | 1);

        assert_ne!(bus_read(&mut sys, m::DMA2_BASE) & (1 << 3), 0);
        assert_eq!(bus_read(&mut sys, DMA_STREAM0) & 1, 0);
        assert_eq!(read32(&mut sys, I2S2_EXT), 0xdead_beef);
        if unmodelled_source {
            assert_eq!(bus_read(&mut sys, SRAM_SCRATCH), 0x1234_5678);
        }
        assert_eq!(sys.lenient_mmio_warnings().len(), 1);
    }
}

#[test]
fn system_reset_clears_values_but_keeps_policy_and_warnings() {
    let mut sys = system(MmioPolicy::Lenient);
    write32(&mut sys, I2S2_EXT, 0xdead_beef);
    assert_eq!(sys.lenient_mmio_warnings().len(), 1);

    sys.reset().unwrap();

    assert_eq!(sys.mmio_policy(), MmioPolicy::Lenient);
    assert_eq!(read32(&mut sys, I2S2_EXT), 0);
    assert_eq!(sys.lenient_mmio_warnings().len(), 1);
    assert!(sys.lenient_mmio_warnings()[0].contains("first access: write32 at 0x40003400"));
    use mimop_core::state::SaveState;
    let bytes = sys.save_state().unwrap();
    let mut restored = system(MmioPolicy::Strict);
    restored.restore_state(&bytes).unwrap();
    assert_eq!(restored.mmio_policy(), MmioPolicy::Lenient);
    assert_eq!(
        restored.lenient_mmio_warnings(),
        sys.lenient_mmio_warnings()
    );
    assert_eq!(restored.save_state().unwrap(), bytes);
}

#[test]
fn documented_reset_values_are_read_and_restored_by_system_reset() {
    let mut sys = system(MmioPolicy::Lenient);
    assert_eq!(read32(&mut sys, I2S2_SR), 2);
    write32(&mut sys, I2S2_SR, 0xdead_beef);
    assert_eq!(read32(&mut sys, I2S2_SR), 0xdead_beef);

    sys.reset().unwrap();

    assert_eq!(read32(&mut sys, I2S2_SR), 2);
    assert_eq!(sys.lenient_mmio_warnings().len(), 1);
    assert!(sys.lenient_mmio_warnings()[0].ends_with("tick 0, pc 0x08000040"));
}

fn lenient_equivalence_system() -> Stm32f411System {
    let mut sys = system(MmioPolicy::Lenient);
    let code: [u16; 12] = [
        0x46c0, 0x46c0, 0x6008, // str r0, [r1]
        0x7014, // strb r4, [r2]
        0x46c0, 0x601f, // str r7, [r3]
        0x46c0, 0x680c, // ldr r4, [r1]
        0x6815, // ldr r5, [r2]
        0x681e, // ldr r6, [r3]
        0x7810, // ldrb r0, [r2]
        0xe7fa, // Repeat reads to verify warning deduplication.
    ];
    let bytes: Vec<u8> = code.iter().flat_map(|insn| insn.to_le_bytes()).collect();
    sys.bus_mut().load_flash(0x40, &bytes);
    sys.cpu_mut().r[..8].copy_from_slice(&[
        0x1122_3344,
        I2S2_EXT,
        I2S2_EXT + 4,
        I2S3_EXT,
        0xaa,
        0,
        0,
        0xaabb_ccdd,
    ]);
    sys
}

#[test]
fn lenient_step_one_and_run_until_agree() {
    const STEPS: u64 = 300;
    let mut stepped = lenient_equivalence_system();
    let mut batched = lenient_equivalence_system();
    for _ in 0..STEPS {
        assert!(stepped.step_one(), "{:?}", stepped.halt_reason());
    }
    batched.run_until(Tick(STEPS));

    assert!(!batched.is_halted(), "{:?}", batched.halt_reason());
    assert_eq!(batched.current_tick(), Tick(STEPS));
    assert_eq!(stepped.current_tick(), batched.current_tick());
    assert_eq!(stepped.snapshot(), batched.snapshot());
    let expected_warnings = [
        "lenient MMIO: unmodelled register 0x40003400 in I2S2ext (0x40003400) treated as a plain register; first access: write32 at 0x40003400, tick 2, pc 0x08000044",
        "lenient MMIO: unmodelled register 0x40003404 in I2S2ext (0x40003400) treated as a plain register; first access: write8 at 0x40003404, tick 3, pc 0x08000046",
        "lenient MMIO: unmodelled register 0x40004000 in I2S3ext (0x40004000) treated as a plain register; first access: write32 at 0x40004000, tick 5, pc 0x0800004a",
    ];
    assert_eq!(stepped.lenient_mmio_warnings(), expected_warnings);
    assert_eq!(batched.lenient_mmio_warnings(), expected_warnings);
}

#[test]
fn strict_batches_while_lenient_steps_cpu_instructions() {
    for policy in [MmioPolicy::Strict, MmioPolicy::Lenient] {
        let mut sys = system(policy);
        let code = [0x46c0_u16, 0xe7fd];
        let bytes: Vec<u8> = code.iter().flat_map(|insn| insn.to_le_bytes()).collect();
        sys.bus_mut().load_flash(0x40, &bytes);
        sys.run_until(Tick(300));
        assert!(!sys.is_halted(), "{:?}", sys.halt_reason());
        if policy == MmioPolicy::Strict {
            assert!(sys.batched_ticks() > 0);
        } else {
            assert_eq!(sys.batched_ticks(), 0);
            assert_eq!(sys.poll_ff_ticks(), 0);
        }
    }
}

#[test]
fn switching_policy_back_to_strict_restores_the_original_halt() {
    let mut sys = system(MmioPolicy::Lenient);
    write32(&mut sys, I2S2_EXT, 0xdead_beef);
    sys.set_mmio_policy(MmioPolicy::Strict);
    assert_eq!(sys.mmio_policy(), MmioPolicy::Strict);
    assert!(sys.lenient_mmio_warnings().is_empty());

    sys.cpu_mut().r[1] = I2S2_EXT;
    load_instruction(&mut sys, LDR);
    assert!(!sys.step_one());
    assert!(
        sys.halt_reason()
            .unwrap()
            .contains("unmodelled silicon address 0x40003400")
    );
}

#[test]
fn lenient_state_round_trips_and_forks() {
    use mimop_core::state::SaveState;
    let mut sys = system(MmioPolicy::Lenient);
    let before_warning = sys.save_state().unwrap();
    let mut early_restored = system(MmioPolicy::Strict);
    early_restored.restore_state(&before_warning).unwrap();
    assert_eq!(early_restored.mmio_policy(), MmioPolicy::Lenient);
    assert!(early_restored.lenient_mmio_warnings().is_empty());
    assert_eq!(early_restored.save_state().unwrap(), before_warning);
    write32(&mut sys, I2S2_EXT, 0x1234_5678);
    let warnings = sys.lenient_mmio_warnings();
    let bytes = sys.save_state().unwrap();
    let mut restored = system(MmioPolicy::Strict);
    restored.restore_state(&bytes).unwrap();
    assert_eq!(restored.mmio_policy(), MmioPolicy::Lenient);
    assert_eq!(restored.lenient_mmio_warnings(), warnings);
    assert_eq!(restored.save_state().unwrap(), bytes);
    let mut fork = restored.fork().unwrap();
    write32(&mut fork, I2S2_EXT, 0xabcdef01);
    assert_eq!(read32(&mut restored, I2S2_EXT), 0x1234_5678);
}

#[test]
fn lenient_saved_run_matches_uninterrupted_run() {
    use mimop_core::state::SaveState;
    let mut uninterrupted = lenient_equivalence_system();
    let mut split = lenient_equivalence_system();
    uninterrupted.run_until(Tick(20));
    split.run_until(Tick(7));
    let bytes = split.save_state().unwrap();
    let mut restored = system(MmioPolicy::Strict);
    restored.restore_state(&bytes).unwrap();
    assert_eq!(restored.save_state().unwrap(), bytes);
    restored.run_until(Tick(20));
    assert_eq!(
        restored.lenient_mmio_warnings(),
        uninterrupted.lenient_mmio_warnings()
    );
    assert_eq!(
        restored.save_state().unwrap(),
        uninterrupted.save_state().unwrap()
    );
}

#[test]
fn strict_state_restores_as_strict() {
    use mimop_core::state::SaveState;
    let strict = system(MmioPolicy::Strict);
    let bytes = strict.save_state().unwrap();
    let mut restored = system(MmioPolicy::Lenient);
    restored.restore_state(&bytes).unwrap();
    assert_eq!(restored.mmio_policy(), MmioPolicy::Strict);
    assert_eq!(restored.save_state().unwrap(), bytes);
}

#[test]
fn strict_and_lenient_match_busy_loop_and_svc_exception() {
    let setup = |policy| {
        let mut sys = system(policy);
        // SVC enters the vector installed by `system`; its handler spins.
        sys.bus_mut()
            .load_flash(11 * 4, &(m::FLASH_BASE + 0x51).to_le_bytes());
        sys.bus_mut().load_flash(0x40, &0xdf00_u16.to_le_bytes());
        sys
    };
    let mut strict = setup(MmioPolicy::Strict);
    let mut lenient = setup(MmioPolicy::Lenient);
    for _ in 0..30 {
        assert!(strict.step_one(), "{:?}", strict.halt_reason());
        assert!(lenient.step_one(), "{:?}", lenient.halt_reason());
    }
    assert_eq!(strict.current_tick(), lenient.current_tick());
    assert_eq!(strict.snapshot(), lenient.snapshot());
    assert_eq!(strict.snapshot().cpu.xpsr & 0x1ff, 11);
    assert_eq!(strict.peek(m::SRAM_BASE, 4), lenient.peek(m::SRAM_BASE, 4));
    assert!(lenient.lenient_mmio_warnings().is_empty());
}

#[test]
fn leniency_does_not_shadow_serial_controllers() {
    let mut sys = system(MmioPolicy::Lenient);
    for (en, bit, address, reset) in [(68, 12, 0x4001_3008, 2), (64, 21, 0x4000_5420, 2)] {
        assert_eq!(read32(&mut sys, address), 0);
        write32(&mut sys, m::RCC_BASE + en, 1 << bit);
        assert_eq!(read32(&mut sys, address), reset);
    }
    assert!(sys.lenient_mmio_warnings().is_empty());
}

#[test]
fn otg_fs_uses_device_registers_in_both_policies() {
    for policy in [MmioPolicy::Strict, MmioPolicy::Lenient] {
        let mut s = system(policy);
        s.cpu_write32(0x4002_3834, 1 << 7).unwrap();
        assert_eq!(s.cpu_read32(0x5000_003c), Ok(0x1200));
        s.cpu_write32(0x5000_0400, 0).unwrap();
        assert!(
            s.bus_mut()
                .take_unsupported()
                .unwrap()
                .contains("OTG_FS host")
        );
        assert!(s.lenient_mmio_warnings().is_empty());
    }
}
