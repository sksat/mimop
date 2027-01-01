use mimop::board::{FaultPolicy, MmioPolicy};
use mimop::debug::DebugTarget;
use mimop::time::Tick;
use mimop_rp2040::bootrom::{BootMode, BootRom, ROM_SIZE};
use mimop_rp2040::bus::WriteKind;
use mimop_rp2040::system::Rp2040System;

const PC: u32 = 0x2000_0000;
const TBMAN: u32 = 0x4006_c100;
const USB_DPRAM: u32 = 0x5010_0000;
const XIP_RESERVED: u32 = 0x1400_0040;
const STR: u16 = 0x6008;
const LDR: u16 = 0x6808;
const STRB: u16 = 0x7008;
const LDRB: u16 = 0x7808;
const STRH: u16 = 0x8008;
const LDRH: u16 = 0x8808;
const PUSH_R0_R1: u16 = 0xb403;
const POP_R0: u16 = 0xbc01;
const STM_R0_R1_R2: u16 = 0xc006;
const LDM_R0_R0_R1: u16 = 0xc803;
const LDM_R0_R1_R2: u16 = 0xc806;

fn system(policy: MmioPolicy) -> Rp2040System {
    let mut sys = Rp2040System::new();
    sys.set_fault_policy(FaultPolicy::HaltBeforeDelivery);
    sys.core0.cpu.sp_main = 0x2004_2000;
    sys.set_mmio_policy(policy);
    sys
}

fn synthetic_rom() -> BootRom {
    let mut image = vec![0; ROM_SIZE];
    image[..4].copy_from_slice(&0x2004_2000u32.to_le_bytes());
    image[4..8].copy_from_slice(&0x101u32.to_le_bytes());
    image[0x10..0x14].copy_from_slice(b"Mu\x01\x03");
    BootRom::new(image).unwrap()
}

fn rom_flash_system(policy: MmioPolicy) -> Rp2040System {
    let mut sys = system(policy);
    sys.set_boot_mode(BootMode::RomFlash(synthetic_rom()))
        .unwrap();
    sys
}

#[test]
fn rom_flash_modelled_qspi_blocks_bypass_the_lenient_store() {
    let mut sys = rom_flash_system(MmioPolicy::Lenient);
    assert_eq!(read32(&mut sys, 0x4006_c000), 1);
    assert_eq!(read32(&mut sys, 0x4000_4014), 0x66);
    assert_eq!(read32(&mut sys, 0x1800_0058), 0x5153_5049);
    write32(&mut sys, 0x4000_4004, 0x1234_5678);
    assert_eq!(read32(&mut sys, 0x4000_4004), 0x1234_5678);
    assert!(sys.lenient_mmio_warnings().is_empty());
    assert_eq!(read32(&mut sys, 0x4003_0100), 0);
    assert_eq!(sys.lenient_mmio_warnings().len(), 1);
    assert!(sys.lenient_mmio_warnings()[0].contains("BUSCTRL"));
    let mut direct = system(MmioPolicy::Lenient);
    assert_eq!(read32(&mut direct, 0x4006_c000), 1);
    assert_eq!(direct.lenient_mmio_warnings().len(), 0);
}

#[test]
fn rom_flash_closed_xip_gate_still_halts_in_lenient_mode() {
    let mut sys = rom_flash_system(MmioPolicy::Lenient);
    assert_eq!(read32(&mut sys, 0x4003_0100), 0);
    assert_eq!(sys.lenient_mmio_warnings().len(), 1);
    assert!(sys.lenient_mmio_warnings()[0].contains("BUSCTRL"));
    let mut strict = rom_flash_system(MmioPolicy::Strict);
    strict.core0.cpu.r[1] = 0x4003_0100;
    strict.bus.sram_mut().load(PC, &LDR.to_le_bytes());
    strict.core0.cpu.pc = PC;
    strict.step_one();
    assert!(strict.is_halted());
    assert!(strict.halt_reason().unwrap().contains("Unmapped"));

    let mut closed = rom_flash_system(MmioPolicy::Lenient);
    closed.core0.cpu.r[1] = 0x1000_0000;
    closed.bus.sram_mut().load(PC, &LDR.to_le_bytes());
    closed.core0.cpu.pc = PC;
    closed.step_one();
    assert!(closed.is_halted());
    assert!(
        closed
            .halt_reason()
            .unwrap()
            .contains("XIP read while SSI not configured")
    );
    assert!(closed.lenient_mmio_warnings().is_empty());
}

#[test]
fn load_flash_bytes_clears_lenient_history() {
    let mut sys = rom_flash_system(MmioPolicy::Lenient);
    write32(&mut sys, 0x4003_0100, 0x1234_5678);
    assert_eq!(read32(&mut sys, 0x4003_0100), 0x1234_5678);
    assert_eq!(sys.lenient_mmio_warnings().len(), 1);
    sys.load_flash_bytes(0x1000_0100, &[0xfe, 0xe7]).unwrap();
    assert!(sys.lenient_mmio_warnings().is_empty());
    assert_eq!(read32(&mut sys, 0x4003_0100), 0);
}

fn spin_elf() -> Vec<u8> {
    let base = 0x2000_0000u32;
    let mut segment = Vec::new();
    segment.extend_from_slice(&0x2004_2000u32.to_le_bytes());
    segment.extend_from_slice(&(base + 9).to_le_bytes());
    segment.extend_from_slice(&0xe7feu16.to_le_bytes());

    let mut elf = vec![0x7f, b'E', b'L', b'F', 1, 1, 1, 0];
    elf.extend_from_slice(&[0; 8]);
    elf.extend_from_slice(&2u16.to_le_bytes());
    elf.extend_from_slice(&40u16.to_le_bytes());
    elf.extend_from_slice(&1u32.to_le_bytes());
    elf.extend_from_slice(&base.to_le_bytes());
    elf.extend_from_slice(&52u32.to_le_bytes());
    elf.extend_from_slice(&0u32.to_le_bytes());
    elf.extend_from_slice(&0u32.to_le_bytes());
    elf.extend_from_slice(&52u16.to_le_bytes());
    elf.extend_from_slice(&32u16.to_le_bytes());
    elf.extend_from_slice(&1u16.to_le_bytes());
    elf.extend_from_slice(&40u16.to_le_bytes());
    elf.extend_from_slice(&0u16.to_le_bytes());
    elf.extend_from_slice(&0u16.to_le_bytes());
    elf.extend_from_slice(&1u32.to_le_bytes());
    elf.extend_from_slice(&84u32.to_le_bytes());
    elf.extend_from_slice(&base.to_le_bytes());
    elf.extend_from_slice(&base.to_le_bytes());
    elf.extend_from_slice(&(segment.len() as u32).to_le_bytes());
    elf.extend_from_slice(&(segment.len() as u32).to_le_bytes());
    elf.extend_from_slice(&5u32.to_le_bytes());
    elf.extend_from_slice(&4u32.to_le_bytes());
    elf.extend_from_slice(&segment);
    elf
}

fn exec0(sys: &mut Rp2040System, instruction: u16) {
    sys.bus.sram_mut().load(PC, &instruction.to_le_bytes());
    sys.core0.cpu.pc = PC;
    sys.step_one();
    assert!(
        !sys.is_halted(),
        "instruction {instruction:#06x} halted: {:?}",
        sys.halt_reason()
    );
}

fn write32(sys: &mut Rp2040System, address: u32, value: u32) {
    sys.core0.cpu.r[0] = value;
    sys.core0.cpu.r[1] = address;
    exec0(sys, STR);
}

fn read32(sys: &mut Rp2040System, address: u32) -> u32 {
    sys.core0.cpu.r[1] = address;
    exec0(sys, LDR);
    sys.core0.cpu.r[0]
}

fn write8(sys: &mut Rp2040System, address: u32, value: u8) {
    sys.core0.cpu.r[0] = u32::from(value);
    sys.core0.cpu.r[1] = address;
    exec0(sys, STRB);
}

fn read8(sys: &mut Rp2040System, address: u32) -> u8 {
    sys.core0.cpu.r[1] = address;
    exec0(sys, LDRB);
    sys.core0.cpu.r[0] as u8
}

fn write16(sys: &mut Rp2040System, address: u32, value: u16) {
    sys.core0.cpu.r[0] = u32::from(value);
    sys.core0.cpu.r[1] = address;
    exec0(sys, STRH);
}

fn read16(sys: &mut Rp2040System, address: u32) -> u16 {
    sys.core0.cpu.r[1] = address;
    exec0(sys, LDRH);
    sys.core0.cpu.r[0] as u16
}

#[test]
fn lenient_push_retries_from_the_original_stack_pointer() {
    let mut sys = system(MmioPolicy::Lenient);
    let sp = TBMAN + 0x100;
    sys.core0.cpu.sp_main = sp;
    sys.core0.cpu.r[0] = 0x1234_5678;
    sys.core0.cpu.r[1] = 0x9abc_def0;

    exec0(&mut sys, PUSH_R0_R1);

    assert_eq!(sys.core0.cpu.sp_main, sp - 8);
    assert_eq!(read32(&mut sys, sp - 8), 0x1234_5678);
    assert_eq!(read32(&mut sys, sp - 4), 0x9abc_def0);
}

#[test]
fn lenient_ldm_with_base_in_list_loads_both_words() {
    let mut sys = system(MmioPolicy::Lenient);
    write32(&mut sys, TBMAN + 4, 0x1234_5678);
    sys.core0.cpu.r[0] = TBMAN;

    exec0(&mut sys, LDM_R0_R0_R1);

    assert_eq!(sys.core0.cpu.r[0], 0);
    assert_eq!(sys.core0.cpu.r[1], 0x1234_5678);
}

#[test]
fn lenient_pop_and_stm_retry_on_the_first_word() {
    let mut sys = system(MmioPolicy::Lenient);
    let address = TBMAN + 0x100;
    sys.core0.cpu.r[0] = address;
    sys.core0.cpu.r[1] = 0x1234_5678;
    sys.core0.cpu.r[2] = 0x9abc_def0;

    exec0(&mut sys, STM_R0_R1_R2);
    assert_eq!(sys.core0.cpu.r[0], address + 8);
    assert_eq!(read32(&mut sys, address), 0x1234_5678);
    assert_eq!(read32(&mut sys, address + 4), 0x9abc_def0);

    sys.core0.cpu.sp_main = address;
    exec0(&mut sys, POP_R0);
    assert_eq!(sys.core0.cpu.r[0], 0x1234_5678);
    assert_eq!(sys.core0.cpu.sp_main, address + 4);
}

#[test]
fn straddling_multiword_transfers_keep_the_strict_fault() {
    const LAST_SRAM_WORD: u32 = 0x2004_1ffc;
    for instruction in [LDM_R0_R1_R2, STM_R0_R1_R2] {
        let run = |policy| {
            let mut sys = system(policy);
            sys.bus
                .sram_mut()
                .load(LAST_SRAM_WORD, &0x1357_9bdf_u32.to_le_bytes());
            sys.core0.cpu.r[0] = LAST_SRAM_WORD;
            sys.core0.cpu.r[1] = 0x1234_5678;
            sys.core0.cpu.r[2] = 0x9abc_def0;
            sys.bus.sram_mut().load(PC, &instruction.to_le_bytes());
            sys.core0.cpu.pc = PC;
            sys.step_one();
            sys
        };
        let strict = run(MmioPolicy::Strict);
        let lenient = run(MmioPolicy::Lenient);

        assert!(strict.is_halted(), "{instruction:#06x}");
        assert_eq!(lenient.halt_reason(), strict.halt_reason());
        assert_eq!(
            format!("{:?}", lenient.core0.cpu),
            format!("{:?}", strict.core0.cpu)
        );
        assert_eq!(
            lenient.bus.sram().read32(LAST_SRAM_WORD),
            strict.bus.sram().read32(LAST_SRAM_WORD)
        );
        assert!(lenient.lenient_mmio_warnings().is_empty());
    }
}

#[test]
fn strict_is_the_default_and_unmodelled_slave_access_halts_as_before() {
    let mut sys = Rp2040System::new();
    sys.set_fault_policy(FaultPolicy::HaltBeforeDelivery);
    sys.core0.cpu.sp_main = 0x2004_2000;
    assert_eq!(sys.mmio_policy(), MmioPolicy::Strict);
    assert!(sys.lenient_mmio_warnings().is_empty());

    sys.core0.cpu.r[1] = TBMAN;
    sys.bus.sram_mut().load(PC, &LDR.to_le_bytes());
    sys.core0.cpu.pc = PC;
    sys.step_one();

    assert!(sys.is_halted());
    assert_eq!(
        sys.halt_reason(),
        Some("BusError(Unmapped { address: 1074184448 }) at core 0 PC=0x20000000, tick=0")
    );
}

#[test]
fn lenient_registers_replicate_before_atomic_aliases() {
    let mut sys = system(MmioPolicy::Lenient);
    assert_eq!(sys.mmio_policy(), MmioPolicy::Lenient);

    write32(&mut sys, TBMAN, 0x1122_3344);
    assert_eq!(read32(&mut sys, TBMAN), 0x1122_3344);

    write8(&mut sys, TBMAN + 1, 0xaa);
    assert_eq!(read32(&mut sys, TBMAN), 0xaaaa_aaaa);
    write16(&mut sys, TBMAN + 2, 0xbbcc);
    assert_eq!(read32(&mut sys, TBMAN), 0xbbcc_bbcc);
    assert_eq!(read8(&mut sys, TBMAN + 1), 0xbb);
    assert_eq!(read16(&mut sys, TBMAN), 0xbbcc);

    write32(&mut sys, TBMAN, 0x1122_3344);
    write8(&mut sys, TBMAN + 0x1001, 0xff);
    assert_eq!(read32(&mut sys, TBMAN), 0xeedd_ccbb);
    write8(&mut sys, TBMAN + 0x2002, 0xf0);
    assert_eq!(read32(&mut sys, TBMAN), 0xfefd_fcfb);
    write8(&mut sys, TBMAN + 0x3003, 0x0f);
    assert_eq!(read32(&mut sys, TBMAN), 0xf0f0_f0f0);
    assert_eq!(read32(&mut sys, TBMAN + 0x1000), 0xf0f0_f0f0);

    assert!(!sys.is_halted());
    assert_eq!(sys.lenient_mmio_warnings().len(), 1);
}

#[test]
fn first_narrow_alias_write_warning_keeps_original_address_and_width() {
    let mut sys = system(MmioPolicy::Lenient);
    write8(&mut sys, TBMAN + 0x1001, 0xa5);

    assert_eq!(read32(&mut sys, TBMAN), 0xa5a5_a5a5);
    assert_eq!(
        sys.lenient_mmio_warnings(),
        vec![
            "lenient MMIO: unmodelled register 0x4006c100 in TBMAN (0x4006c000) treated as a plain register; first access: write8 at 0x4006d101, tick 0, pc 0x20000000"
        ]
    );
}

#[test]
fn warnings_are_recorded_once_per_register_with_the_first_tick() {
    let mut sys = system(MmioPolicy::Lenient);
    write32(&mut sys, TBMAN, 1);
    write32(&mut sys, TBMAN + 0x1000, 2);
    read32(&mut sys, TBMAN + 4);
    read32(&mut sys, TBMAN + 0x2004);

    let warnings = sys.lenient_mmio_warnings();
    assert_eq!(warnings.len(), 2);
    assert_eq!(
        warnings[0],
        "lenient MMIO: unmodelled register 0x4006c100 in TBMAN (0x4006c000) treated as a plain register; first access: write32 at 0x4006c100, tick 0, pc 0x20000000"
    );
    assert_eq!(
        warnings[1],
        "lenient MMIO: unmodelled register 0x4006c104 in TBMAN (0x4006c000) treated as a plain register; first access: read32 at 0x4006c104, tick 2, pc 0x20000000"
    );
}

#[test]
fn lenient_mode_still_halts_on_a_bus_hole() {
    let mut sys = system(MmioPolicy::Lenient);
    sys.core0.cpu.r[1] = 0x4006_8000;
    sys.bus.sram_mut().load(PC, &LDR.to_le_bytes());
    sys.core0.cpu.pc = PC;
    sys.step_one();

    assert!(sys.is_halted());
    assert_eq!(
        sys.halt_reason(),
        Some("BusError(Unmapped { address: 1074167808 }) at core 0 PC=0x20000000, tick=0")
    );
    assert!(sys.lenient_mmio_warnings().is_empty());
}

#[test]
fn usb_dpram_stays_on_the_modelled_path_in_both_policies() {
    // §4.1.2.7 permits narrow accesses but no atomic DPRAM aliases.
    for policy in [MmioPolicy::Strict, MmioPolicy::Lenient] {
        let mut sys = system(policy);
        write32(&mut sys, USB_DPRAM, 0x1122_3344);
        write32(&mut sys, USB_DPRAM + 0x0ffc, 0xaabb_ccdd);
        write8(&mut sys, USB_DPRAM + 1, 0xaa);

        assert_eq!(read32(&mut sys, USB_DPRAM), 0x1122_aa44);
        assert_eq!(read32(&mut sys, USB_DPRAM + 0x0ffc), 0xaabb_ccdd);
        write16(&mut sys, USB_DPRAM + 2, 0xbeef);
        assert_eq!(read32(&mut sys, USB_DPRAM), 0xbeef_aa44);
        assert_eq!(sys.read_memory(USB_DPRAM + 0x1000, &mut [0; 4]), 0);
        write32(&mut sys, 0x4000_f000, 1 << 24);
        write32(&mut sys, 0x5011_2094, 1 << 4);
        assert_eq!(read32(&mut sys, 0x5011_0098), 1 << 4);
        write32(&mut sys, 0x5011_3094, 1 << 4);
        assert_eq!(read32(&mut sys, 0x5011_0098), 0);
        assert!(!sys.is_halted(), "{policy:?}");
        assert!(sys.lenient_mmio_warnings().is_empty(), "{policy:?}");
    }
}

#[test]
fn xip_control_alias_uses_the_same_lenient_register() {
    let mut sys = system(MmioPolicy::Lenient);
    write32(&mut sys, XIP_RESERVED, 0x1122_3344);
    write8(&mut sys, XIP_RESERVED + 0x2001, 0xa5);
    assert_eq!(read32(&mut sys, XIP_RESERVED), 0xb5a7_b7e5);
    assert_eq!(sys.lenient_mmio_warnings().len(), 1);
}

#[test]
fn both_cpu_cores_share_one_lenient_store() {
    let mut sys = system(MmioPolicy::Lenient);
    sys.bus.sram_mut().load(PC, &STR.to_le_bytes());
    sys.core0.cpu.pc = PC;
    sys.core0.cpu.r[0] = 0xcafe_babe;
    sys.core0.cpu.r[1] = TBMAN;

    let core1_pc = 0x2000_0100;
    sys.bus.sram_mut().load(core1_pc, &0x680a_u16.to_le_bytes());
    sys.launch_core1(core1_pc, 0x2004_1000, 0);
    sys.core1.cpu.r[1] = TBMAN;

    sys.step_one();

    assert!(!sys.is_halted(), "{:?}", sys.halt_reason());
    assert_eq!(sys.core1.cpu.r[2], 0xcafe_babe);
    assert_eq!(sys.lenient_mmio_warnings().len(), 1);
}

#[test]
fn core1_first_access_records_core1_pc() {
    let setup = || {
        let mut sys = system(MmioPolicy::Lenient);
        sys.bus.sram_mut().load(PC, &0xe7fe_u16.to_le_bytes());
        sys.core0.cpu.pc = PC;
        let core1_pc = PC + 0x100;
        let code = [LDR, 0xe7fd];
        let bytes: Vec<u8> = code.iter().flat_map(|insn| insn.to_le_bytes()).collect();
        sys.bus.sram_mut().load(core1_pc, &bytes);
        sys.launch_core1(core1_pc, 0x2004_1000, 0);
        sys.core1.cpu.r[1] = TBMAN;
        sys
    };
    let mut stepped = setup();
    let mut batched = setup();
    for _ in 0..300 {
        assert!(stepped.step_one().is_some());
    }
    batched.run_until(Tick(300));

    assert!(!batched.is_halted(), "{:?}", batched.halt_reason());
    assert_eq!(
        stepped.lenient_mmio_warnings(),
        batched.lenient_mmio_warnings()
    );
    assert_eq!(stepped.lenient_mmio_warnings().len(), 1);
    assert!(stepped.lenient_mmio_warnings()[0].ends_with(", pc 0x20000100"));
}

#[test]
fn dma_and_cpu_share_lenient_registers() {
    let mut sys = system(MmioPolicy::Lenient);
    write32(&mut sys, TBMAN, 0xdead_beef);
    sys.bus.sram_mut().load(PC, &0xe7fe_u16.to_le_bytes());
    sys.core0.cpu.pc = PC;

    let destination = 0x2000_3000;
    sys.bus
        .sram_mut()
        .load(destination, &0x1234_5678_u32.to_le_bytes());
    sys.dma.write_reg(0x00, TBMAN, WriteKind::Normal);
    sys.dma.write_reg(0x04, destination, WriteKind::Normal);
    sys.dma.write_reg(0x08, 1, WriteKind::Normal);
    sys.dma
        .write_reg(0x0c, 1 | (2 << 2) | (0x3f << 15), WriteKind::Normal);

    sys.step_one();

    assert_eq!(sys.bus.sram().read32(destination), Some(0xdead_beef));
    assert_eq!(sys.lenient_mmio_warnings().len(), 1);

    sys.bus
        .sram_mut()
        .load(destination, &0x1234_5678u32.to_le_bytes());
    sys.dma.write_reg(0x00, destination, WriteKind::Normal);
    sys.dma.write_reg(0x04, TBMAN, WriteKind::Normal);
    sys.dma.write_reg(0x08, 1, WriteKind::Normal);
    sys.dma
        .write_reg(0x0c, 1 | (2 << 2) | (0x3f << 15), WriteKind::Normal);
    sys.step_one();

    assert_eq!(read32(&mut sys, TBMAN), 0x1234_5678);
    assert_eq!(sys.lenient_mmio_warnings().len(), 1);
}

#[test]
fn chip_and_debugger_resets_restore_documented_values_but_keep_policy_and_warnings() {
    let mut sys = system(MmioPolicy::Lenient);
    assert_eq!(read32(&mut sys, TBMAN), 0);
    write32(&mut sys, TBMAN, 0xdead_beef);
    assert_eq!(sys.lenient_mmio_warnings().len(), 1);

    sys.run_pin_reset();

    assert_eq!(read32(&mut sys, TBMAN), 0);
    assert_eq!(sys.lenient_mmio_warnings().len(), 1);
    assert_eq!(sys.mmio_policy(), MmioPolicy::Lenient);

    write32(&mut sys, TBMAN, 0xcafe_babe);
    DebugTarget::reset(&mut sys);

    assert_eq!(read32(&mut sys, TBMAN), 0);
    assert_eq!(sys.lenient_mmio_warnings().len(), 1);
    assert_eq!(sys.mmio_policy(), MmioPolicy::Lenient);
}

#[test]
fn watchdog_reset_restores_documented_values_but_keeps_warnings() {
    let mut sys = system(MmioPolicy::Lenient);
    write32(&mut sys, TBMAN, 0xdead_beef);
    sys.bus.sram_mut().load(PC, &0xe7fe_u16.to_le_bytes());
    sys.core0.cpu.pc = PC;
    sys.set_boot_params(PC, 0x2004_2000, 0);
    sys.periph
        .watchdog
        .write(0, 1 << 31, WriteKind::Set, sys.current_tick.0);
    sys.refresh_system_deadline();

    sys.step_one();

    assert_eq!(read32(&mut sys, TBMAN), 0);
    assert_eq!(sys.lenient_mmio_warnings().len(), 1);
    assert_eq!(sys.mmio_policy(), MmioPolicy::Lenient);
    use mimop::state::SaveState;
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
fn firmware_reload_drops_values_and_warning_history() {
    let mut sys = system(MmioPolicy::Lenient);
    write32(&mut sys, TBMAN, 0xdead_beef);
    assert_eq!(sys.lenient_mmio_warnings().len(), 1);

    sys.load_elf(&spin_elf()).unwrap();

    assert!(sys.lenient_mmio_warnings().is_empty());
    assert_eq!(read32(&mut sys, TBMAN), 0);
    assert_eq!(sys.lenient_mmio_warnings().len(), 1);
    assert!(sys.lenient_mmio_warnings()[0].contains("first access: read32 at 0x4006c100"));

    write32(&mut sys, TBMAN, 0xcafe_babe);
    let warnings = sys.lenient_mmio_warnings();
    assert!(sys.load_elf(&[]).is_err());
    assert_eq!(read32(&mut sys, TBMAN), 0xcafe_babe);
    assert_eq!(sys.lenient_mmio_warnings(), warnings);
}

fn lenient_equivalence_system() -> Rp2040System {
    let mut sys = system(MmioPolicy::Lenient);
    let code: [u16; 13] = [
        0x46c0, 0x46c0, 0x6008, // str r0, [r1]
        0x7014, // strb r4, [r2]
        0x46c0, 0x602e, // str r6, [r5] (atomic SET alias)
        0x601f, // str r7, [r3]
        0x46c0, 0x680c, // ldr r4, [r1]
        0x6815, // ldr r5, [r2]
        0x681e, // ldr r6, [r3]
        0x7810, // ldrb r0, [r2]
        0xe7fa, // Repeat reads to verify warning deduplication.
    ];
    let bytes: Vec<u8> = code.iter().flat_map(|insn| insn.to_le_bytes()).collect();
    sys.bus.sram_mut().load(PC, &bytes);
    sys.core0.cpu.pc = PC;
    sys.core0.cpu.r = [
        0x1122_3344,
        TBMAN,
        TBMAN + 4,
        XIP_RESERVED,
        0xaa,
        TBMAN + 0x2000,
        0xf0,
        0xaabb_ccdd,
        0,
        0,
        0,
        0,
        0,
    ];
    sys
}

#[test]
fn lenient_step_one_and_run_until_agree() {
    const STEPS: u64 = 300;
    let mut stepped = lenient_equivalence_system();
    let mut batched = lenient_equivalence_system();
    for _ in 0..STEPS {
        assert!(stepped.step_one().is_some(), "{:?}", stepped.halt_reason());
    }
    batched.run_until(Tick(STEPS));

    assert!(!batched.is_halted(), "{:?}", batched.halt_reason());
    assert_eq!(batched.current_tick, Tick(STEPS));
    assert_eq!(stepped.current_tick, batched.current_tick);
    assert_eq!(
        format!("{:?}", stepped.core0.cpu),
        format!("{:?}", batched.core0.cpu)
    );
    let expected_warnings = [
        "lenient MMIO: unmodelled register 0x4006c100 in TBMAN (0x4006c000) treated as a plain register; first access: write32 at 0x4006c100, tick 2, pc 0x20000004",
        "lenient MMIO: unmodelled register 0x4006c104 in TBMAN (0x4006c000) treated as a plain register; first access: write8 at 0x4006c104, tick 3, pc 0x20000006",
        "lenient MMIO: unmodelled register 0x14000040 in XIP_CTRL (0x14000000) treated as a plain register; first access: write32 at 0x14000040, tick 6, pc 0x2000000c",
    ];
    assert_eq!(stepped.lenient_mmio_warnings(), expected_warnings);
    assert_eq!(batched.lenient_mmio_warnings(), expected_warnings);
}

#[test]
fn strict_fuses_while_lenient_steps_cpu_instructions() {
    for policy in [MmioPolicy::Strict, MmioPolicy::Lenient] {
        let mut sys = system(policy);
        let code = [0x46c0_u16, 0xe7fd];
        let bytes: Vec<u8> = code.iter().flat_map(|insn| insn.to_le_bytes()).collect();
        sys.bus.sram_mut().load(PC, &bytes);
        sys.core0.cpu.pc = PC;
        sys.run_until(Tick(300));
        assert!(!sys.is_halted(), "{:?}", sys.halt_reason());
        if policy == MmioPolicy::Strict {
            assert!(sys.fused_ticks() > 0);
        } else {
            assert_eq!(sys.fused_ticks(), 0);
            assert_eq!(sys.batched_ticks(), 0);
        }
    }
}

#[test]
fn lenient_run_until_records_access_after_a_quiet_fused_candidate() {
    let mut sys = system(MmioPolicy::Lenient);
    let mut code = vec![0x46c0_u16; 64];
    code.extend([STR, 0xe7fe]);
    let bytes: Vec<u8> = code.iter().flat_map(|insn| insn.to_le_bytes()).collect();
    sys.bus.sram_mut().load(PC, &bytes);
    sys.core0.cpu.pc = PC;
    sys.core0.cpu.r[0] = 0x1234_5678;
    sys.core0.cpu.r[1] = TBMAN;
    sys.run_until(Tick(100));
    assert!(!sys.is_halted(), "{:?}", sys.halt_reason());
    assert_eq!(sys.fused_ticks(), 0);
    assert_eq!(sys.batched_ticks(), 0);
    assert_eq!(sys.lenient_mmio_warnings().len(), 1);
    assert!(sys.lenient_mmio_warnings()[0].contains("tick 64, pc 0x20000080"));
}

#[test]
fn debugger_peek_and_poke_do_not_access_the_lenient_store() {
    let mut sys = system(MmioPolicy::Lenient);
    write32(&mut sys, TBMAN, 0xdead_beef);
    let warnings = sys.lenient_mmio_warnings();

    let mut bytes = [0xff; 4];
    assert_eq!(DebugTarget::read_memory(&sys, TBMAN, &mut bytes), 0);
    assert_eq!(
        DebugTarget::write_memory(&mut sys, TBMAN, &1u32.to_le_bytes()),
        0
    );

    assert_eq!(read32(&mut sys, TBMAN), 0xdead_beef);
    assert_eq!(sys.lenient_mmio_warnings(), warnings);
}

#[test]
fn lenient_state_round_trips_and_forks() {
    use mimop::state::SaveState;
    let mut sys = system(MmioPolicy::Lenient);
    let before_warning = sys.save_state().unwrap();
    let mut early_restored = system(MmioPolicy::Strict);
    early_restored.restore_state(&before_warning).unwrap();
    assert_eq!(early_restored.mmio_policy(), MmioPolicy::Lenient);
    assert!(early_restored.lenient_mmio_warnings().is_empty());
    assert_eq!(early_restored.save_state().unwrap(), before_warning);
    write32(&mut sys, TBMAN, 0x1234_5678);
    let warnings = sys.lenient_mmio_warnings();
    let bytes = sys.save_state().unwrap();
    let mut restored = system(MmioPolicy::Strict);
    restored.restore_state(&bytes).unwrap();
    assert_eq!(restored.mmio_policy(), MmioPolicy::Lenient);
    assert_eq!(restored.lenient_mmio_warnings(), warnings);
    assert_eq!(restored.save_state().unwrap(), bytes);
    let mut fork = restored.fork().unwrap();
    write32(&mut fork, TBMAN, 0xabcdef01);
    assert_eq!(read32(&mut restored, TBMAN), 0x1234_5678);
}

#[test]
fn lenient_saved_run_matches_uninterrupted_run() {
    use mimop::state::SaveState;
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
    use mimop::state::SaveState;
    let strict = system(MmioPolicy::Strict);
    let bytes = strict.save_state().unwrap();
    let mut restored = system(MmioPolicy::Lenient);
    restored.restore_state(&bytes).unwrap();
    assert_eq!(restored.mmio_policy(), MmioPolicy::Strict);
    assert_eq!(restored.save_state().unwrap(), bytes);
}

#[test]
fn strict_and_lenient_match_dual_core_sram_contention() {
    const DATA: u32 = 0x2000_0200;
    let setup = |policy| {
        let mut sys = system(policy);
        // Both cores repeatedly write the same SRAM bank; CPU1 retries on contention.
        let code = [STR, 0x3001, 0xe7fc];
        let bytes: Vec<u8> = code.iter().flat_map(|insn| insn.to_le_bytes()).collect();
        sys.bus.sram_mut().load(PC, &bytes);
        let pc1 = PC + 0x100;
        sys.bus.sram_mut().load(pc1, &bytes);
        sys.core0.cpu.pc = PC;
        sys.core0.cpu.r[0] = 1;
        sys.core0.cpu.r[1] = DATA;
        sys.launch_core1(pc1, 0x2004_1000, 0);
        sys.core1.cpu.r[0] = 2;
        sys.core1.cpu.r[1] = DATA;
        sys
    };
    let mut strict = setup(MmioPolicy::Strict);
    let mut lenient = setup(MmioPolicy::Lenient);
    for _ in 0..60 {
        assert!(strict.step_one().is_some());
        assert!(lenient.step_one().is_some());
    }
    assert_eq!(strict.current_tick, lenient.current_tick);
    assert_eq!(
        format!("{:?}", strict.core0.cpu),
        format!("{:?}", lenient.core0.cpu)
    );
    assert_eq!(
        format!("{:?}", strict.core1.cpu),
        format!("{:?}", lenient.core1.cpu)
    );
    assert_eq!(
        strict.bus.sram().read32(DATA),
        lenient.bus.sram().read32(DATA)
    );
    assert!(lenient.lenient_mmio_warnings().is_empty());
}

#[test]
fn busctrl_counts_apb_and_acknowledges_priority() {
    // RP2040 §2.1.1.2, Tables 6–9.
    let mut sys = system(MmioPolicy::Strict);
    let base = 0x4003_0000;
    write32(&mut sys, base, 0xffff);
    assert_eq!(read32(&mut sys, base), 0x1111);
    assert_eq!(read32(&mut sys, base + 4), 1);
    write32(&mut sys, base + 12, 1);
    write32(&mut sys, base + 8, 123);
    read32(&mut sys, 0x4006_c000);
    assert_eq!(read32(&mut sys, base + 8), 2);
}

#[test]
fn bypass_selects_live_pad_before_synchronizer_settles() {
    // RP2040 §2.21, Table 365.
    let mut sys = system(MmioPolicy::Strict);
    write32(&mut sys, 0x4000_400c, 1);
    sys.set_gpio_input(3);
    assert_eq!(read32(&mut sys, 0xd000_0004) & 3, 1);
    assert_eq!(read32(&mut sys, 0xd000_0004) & 3, 1);
    assert_eq!(read32(&mut sys, 0xd000_0004) & 3, 3);
}
