#[path = "hazard3/firmware.rs"]
mod firmware;
use firmware::assemble;
use mimop_core::{board::RegValue, state::SaveState, time::Tick};
use mimop_rp2350::system::{Arch, CpuCore, Rp2350System};
const RAM: u32 = 0x2000_0000;
const FLASH: u32 = 0x1000_0000;

fn load(base: u32, code: &str) -> Option<Rp2350System> {
    let mut s = Rp2350System::new();
    let elf = assemble(base, code)?;
    s.load_elf(&elf).unwrap();
    Some(s)
}
fn reg(s: &Rp2350System, name: &str, v: u32) {
    assert_eq!(
        s.cpu_registers().get(name),
        Some(RegValue::U32(v)),
        "{name}: {:?}",
        s.halt_reason()
    );
}
#[test]
fn machine_and_image_entry() {
    let Some(mut elf) = assemble(
        FLASH,
        ".word 0xffffded3,0x11010142,0x344,_start+32,0x20080100,0x4ff,0,0xab123579\nli a0,17",
    ) else {
        return;
    };
    let mut s = Rp2350System::new();
    let target = s.load_elf(&elf).unwrap();
    assert_eq!(target.entry_point, FLASH + 32);
    assert_eq!(s.arch_sel().core1, Arch::RiscV);
    reg(&s, "sp", 0x20080100);
    assert!(s.step_one());
    reg(&s, "x10", 17);
    elf[18..20].copy_from_slice(&40u16.to_le_bytes());
    s.load_elf(&elf).unwrap();
    assert!(matches!(s.core0, CpuCore::Arm(_)));
    assert!(matches!(s.core1, CpuCore::Arm(_)));
    elf[18..20].copy_from_slice(&99u16.to_le_bytes());
    assert!(s.load_elf(&elf).unwrap_err().to_string().contains("99"));
}
#[test]
fn split_fetch_gpio_and_reset() {
    for base in [RAM, FLASH] {
        let Some(mut s) = load(
            base,
            "c.nop\n.option norvc\nlui a0,0xd0000\nli a1,8\nsw a1,16(a0)\nlw a2,16(a0)\ncsrr a3,mtvec\ncsrr a4,mhartid",
        ) else {
            return;
        };
        s.run_until(Tick(64));
        assert!(!s.is_halted(), "{:?}", s.halt_reason());
        assert_eq!(s.batched_ticks(), 0);
        reg(&s, "a2", 8);
        reg(&s, "a3", 0x7ffc);
        reg(&s, "a4", 0);
        assert_eq!(s.periph.sio_debug_read(0, 16), 8);
    }
}
#[test]
fn live_code_store() {
    let Some(mut s) = load(
        RAM,
        ".option norvc\ncall f\nla t0,f\nli t1,0x02a00513\nsw t1,0(t0)\nfence.i\ncall f\nj done\nf: li a0,1\nret\ndone:",
    ) else {
        return;
    };
    s.run_until(Tick(30));
    reg(&s, "a0", 42);
}
#[test]
fn restore_between_lr_sc() {
    let Some(mut s) = load(
        RAM,
        "li t0,0x20005000\nli t1,7\nlr.w a0,(t0)\nsc.w a1,t1,(t0)\nlw a2,0(t0)\nsc.w a3,t1,(t0)",
    ) else {
        return;
    };
    s.run_until(Tick(3));
    let mut other = Rp2350System::new();
    other.restore_state(&s.save_state().unwrap()).unwrap();
    for sys in [&mut s, &mut other] {
        sys.run_until(Tick(20));
        reg(sys, "a1", 0);
        reg(sys, "a2", 7);
        reg(sys, "a3", 1);
    }
    assert_eq!(s.save_state().unwrap(), other.save_state().unwrap());
}
#[test]
fn all_amos_clear_lr() {
    for (op, expected) in [
        ("swap", 3),
        ("add", 1),
        ("xor", 0xffff_fffd),
        ("and", 2),
        ("or", u32::MAX),
        ("min", u32::MAX - 1),
        ("max", 3),
        ("minu", 3),
        ("maxu", u32::MAX - 1),
    ] {
        let Some(mut s) = load(
            RAM,
            &format!(
                "li t0,0x20005000\nli t1,-2\nsw t1,0(t0)\nli t1,3\nlr.w a0,(t0)\namo{op}.w a1,t1,(t0)\nsc.w a2,t1,(t0)\nlw a3,0(t0)"
            ),
        ) else {
            return;
        };
        s.run_until(Tick(20));
        reg(&s, "a1", u32::MAX - 1);
        reg(&s, "a2", 1);
        reg(&s, "a3", expected);
    }
}
#[test]
fn dma_and_arm_stores_break_reservation() {
    for (off, sc) in [(4, 1), (16, 0)] {
        let Some(mut s) = load(
            RAM,
            &format!(
                "li t0,0x20005000\nli t1,0x50000000\nsw t0,0(t1)\naddi t2,t0,{off}\nsw t2,4(t1)\nli t2,1\nsw t2,8(t1)\nli t2,0x7e0009\nlr.w a0,(t0)\nsw t2,12(t1)\nnop\nsc.w a1,t1,(t0)"
            ),
        ) else {
            return;
        };
        s.run_until(Tick(30));
        reg(&s, "a1", sc);
        let Some(mut s) = load(RAM, "li t0,0x20005000\nlr.w a0,(t0)\nnop\nsc.w a1,t0,(t0)") else {
            return;
        };
        s.core1 = CpuCore::Arm(Default::default());
        s.bus.sram_mut().load(RAM + 256, &[0x01, 0x60, 0xfe, 0xe7]);
        s.run_until(Tick(2));
        s.launch_core1(RAM + 257, RAM + 4096, 0);
        let CpuCore::Arm(cpu) = &mut s.core1 else {
            unreachable!()
        };
        cpu.reg.r[0] = 0x20005000 + off;
        // Store before SC on the following core 0 tick.
        s.run_until(Tick(10));
        reg(&s, "a1", sc);
    }
}
#[test]
fn faults_and_stage_boundaries() {
    for (code, reason) in [
        ("li t0,0x10000000\namoadd.w a0,t0,(t0)", "mcause=7"),
        ("li t0,0xe000ed08\nlw a0,0(t0)", "mcause=5"),
        (
            "li t0,0x40060000\nli t1,0x20000\ncsrw mstatus,t1\nsw zero,0(t0)",
            "mcause=7",
        ),
        ("li t0,0xd0000000\nsw zero,0x1a4(t0)", "MTIME"),
        ("li t0,0xd0000000\nlw a0,0x1b0(t0)", "MTIME"),
        ("li t0,0xd0000000\nli t1,1\nsw t1,0x1a0(t0)", "SOFTIRQ"),
        ("li t0,0xd0000000\nsw zero,0x180(t0)", "doorbell"),
        ("li t0,0xd0000000\nsw zero,0x54(t0)", "core1"),
        ("li t0,0x7df6\nlhu a0,0(t0)", "ROM"),
        ("jalr zero,128(zero)", "ROM"),
        ("wfi", "WFI"),
        (".word 0x2033", "block"),
        (".word 0x102033", "unblock"),
        ("li t0,0x800\ncsrw mie,t0\ncsrsi mstatus,8", "interrupt"),
        (".word 0xffffffff", "mcause=2"),
        (
            "la t0,bad\ncsrw mtvec,t0\n.balign 4\nbad: ecall",
            "mcause=11",
        ),
    ] {
        let Some(mut s) = load(RAM, code) else { return };
        s.run_until(Tick(100));
        let msg = s.halt_reason().unwrap_or("running");
        assert!(
            msg.contains(reason) && msg.contains("pc=0x"),
            "{code}: {msg}"
        );
    }
}
#[test]
fn reject_debug_and_second_hart() {
    let Some(mut s) = load(RAM, "nop") else {
        return;
    };
    s.debug_reset();
    assert!(s.halt_reason().unwrap().contains("debug"));
    let Some(mut s) = load(RAM, "nop") else {
        return;
    };
    s.launch_core1(RAM, 0, 0);
    assert!(s.halt_reason().unwrap().contains("core1"));
}

#[test]
fn accessctrl_and_mprv() {
    // Allow PMP data access to SRAM while keeping the program in M-mode.
    for (perm, expected) in [(0x1b, Some(1)), (0x1f, Some(1)), (0x1c, None), (0x2b, None)] {
        let Some(mut s) = load(
            FLASH,
            &format!(
                "
 li t0,0x40060000
 li t1,0xacce00{perm:02x}
 sw t1,0x1c(t0)
 li t0,0x3fffffff
 csrw pmpaddr0,t0
 li t0,31
 csrw pmpcfg0,t0
 li t0,0x20000000
 lr.w a0,(t0)
 li t1,0x20000
 csrw mstatus,t1
 sc.w a1,t1,(t0)
 "
            ),
        ) else {
            return;
        };
        s.run_until(Tick(40));
        if let Some(sc) = expected {
            assert!(!s.is_halted(), "{:?}", s.halt_reason());
            reg(&s, "a1", sc);
        } else {
            assert!(s.halt_reason().unwrap().contains("mcause="));
        }
    }
}
#[test]
fn configuration_without_delivery() {
    let Some(mut s) = load(
        RAM,
        "li t0,0x888\ncsrw mie,t0\ncsrr a0,mie\ncsrw mie,zero\ncsrsi mstatus,8",
    ) else {
        return;
    };
    s.run_until(Tick(20));
    assert!(!s.is_halted());
    reg(&s, "a0", 0x888);
}
#[test]
fn pending_dma_interrupt_stops_execution() {
    let Some(mut s) = load(
        RAM,
        "li t0,0x50000000\nli t1,1\nsw t1,0x404(t0)\nsw t1,0x408(t0)",
    ) else {
        return;
    };
    s.run_until(Tick(20));
    assert!(s.halt_reason().unwrap().contains("interrupt 10"));
}
#[test]
fn rom_flash_rejects_riscv() {
    use mimop_rp2350::bootrom::{BootMode, BootRom, ROM_SIZE};
    let Some(elf) = assemble(FLASH, "nop") else {
        return;
    };
    let mut bytes = vec![0; ROM_SIZE];
    bytes[4..8].copy_from_slice(&0xa1u32.to_le_bytes());
    bytes[0x10..0x14].copy_from_slice(b"Mu\x02\x04");
    let mut s = Rp2350System::new();
    s.set_boot_mode(BootMode::RomFlash(BootRom::new(bytes).unwrap()))
        .unwrap();
    assert!(s.load_elf(&elf).unwrap_err().to_string().contains("RISC-V"));
}
#[test]
fn watchdog_and_core1_release_stop_at_rom_boundary() {
    for (code, reason) in [
        ("li t0,0x40018000\nli t1,0x800000\nsw t1,8(t0)", "ROM"),
        (
            "li t0,0x4001a000\nli t1,0x1000000\nsw t1,4(t0)\nli t0,0x4001b000\nsw t1,4(t0)",
            "core1",
        ),
    ] {
        let Some(mut s) = load(RAM, code) else { return };
        s.run_until(Tick(20));
        if reason == "ROM" {
            s.inject_watchdog_reset();
        }
        assert!(
            s.halt_reason().is_some_and(|msg| msg.contains(reason)),
            "{:?}",
            s.halt_reason()
        );
    }
}

#[test]
fn handled_fault_resumes_at_mepc() {
    let Some(mut s) = load(
        RAM,
        ".option norvc
 la t0,handler
 csrw mtvec,t0
 ecall
 li a0,42
 j done
 handler: csrr t1,mepc
 addi t1,t1,4
 csrw mepc,t1
 mret
 done:",
    ) else {
        return;
    };
    s.run_until(Tick(20));
    reg(&s, "a0", 42);
}
#[test]
fn mixed_arm_core0_uses_reference_even_with_dormant_hart() {
    use mimop_rp2350::system::ArchSel;
    let mut s = Rp2350System::with_arch(ArchSel {
        core0: Arch::Arm,
        core1: Arch::RiscV,
    });
    s.bus.sram_mut().load(RAM, &[0xfe, 0xe7]);
    let CpuCore::Arm(cpu) = &mut s.core0 else {
        unreachable!()
    };
    cpu.reg.set_pc(RAM);
    s.run_until(Tick(512));
    assert_eq!(s.current_tick(), Tick(512));
    assert_eq!(s.batched_ticks(), 0);
}

#[test]
fn peer_sev_stops_instead_of_silently_losing_unblock() {
    let Some(mut s) = load(RAM, "nop") else {
        return;
    };
    s.core1 = CpuCore::Arm(Default::default());
    s.bus.sram_mut().load(RAM + 256, &[0x40, 0xbf, 0xfe, 0xe7]);
    s.launch_core1(RAM + 257, RAM + 4096, 0);
    s.run_until(Tick(4));
    assert!(s.halt_reason().is_some_and(|msg| msg.contains("unblock")));
}

#[test]
fn mprv_does_not_deprivilege_instruction_fetch() {
    let Some(mut s) = load(
        FLASH,
        "
 li t0,0x40060000
 li t1,0xacce0018
 sw t1,0x18(t0)
 li t1,0x20000
 csrw mstatus,t1
 li a0,42
 li t0,0x40070000
 lw a1,0(t0)",
    ) else {
        return;
    };
    s.run_until(Tick(20));
    reg(&s, "a0", 42);
    assert!(s.halt_reason().is_some_and(|msg| msg.contains("mcause=5")));
}

#[test]
fn image_start_ignores_elf_entry_and_arm_metadata() {
    let Some(mut elf) = assemble(
        RAM,
        "li a0,42\nj done\n.balign 4\n.word 0xffffded3,0x10010142,0x344,0x20002001,0x20081000,0x4ff,0,0xab123579\ndone:",
    ) else {
        return;
    };
    elf[24..28].copy_from_slice(&0x20003000u32.to_le_bytes());
    let mut s = Rp2350System::new();
    s.scs0.write(0xd08, RAM + 0x400);
    let result = s.load_elf(&elf).unwrap();
    assert_eq!(result.entry_point, RAM);
    assert_eq!(s.scs0.read(0xd08), RAM + 0x400);
    reg(&s, "sp", 0);
    assert!(s.step_one());
    reg(&s, "a0", 42);
}

#[test]
fn trap_handler_spinning_at_vector_reports_original_fault() {
    let Some(mut s) = load(
        RAM,
        ".option norvc\nla t0,handler\ncsrw mtvec,t0\necall\nhandler: j handler",
    ) else {
        return;
    };
    s.run_until(Tick(64));
    assert!(
        s.halt_reason()
            .is_some_and(|reason| reason.contains("mcause=11") && reason.contains("pc=0x2000"))
    );
}

#[test]
fn user_fetch_requires_core_and_nonsecure_permissions() {
    for (permission, allowed) in [(0x1b, true), (0x1c, false)] {
        let Some(mut s) = load(
            RAM,
            &format!(
                "
 li t0,0x40060000
 li t1,0xacce00{permission:02x}
 sw t1,0x18(t0)
 li t0,0x3fffffff
 csrw pmpaddr0,t0
 li t0,31
 csrw pmpcfg0,t0
 li t0,0x10000000
 csrw mepc,t0
 csrw mstatus,zero
 mret"
            ),
        ) else {
            return;
        };
        s.bus
            .xip_mut()
            .load(FLASH, &[0x13, 0x05, 0xa0, 0x02, 0x01, 0xa0]);
        s.run_until(Tick(32));
        if allowed {
            reg(&s, "a0", 42);
            assert!(!s.is_halted(), "{:?}", s.halt_reason());
        } else {
            assert!(s.halt_reason().unwrap().contains("mcause=1"));
        }
    }
}

#[test]
fn elf_selection_keeps_e6_override() {
    use mimop_rp2350::errata::{ChipVariant, ErrataConfig, Override};
    let mut s = Rp2350System::with_errata(
        ErrataConfig::new(ChipVariant::rp2350_default())
            .with_override("RP2350-E6", Override::ForceOff),
    )
    .unwrap();
    let Some(elf) = assemble(RAM, "nop") else {
        return;
    };
    s.load_elf(&elf).unwrap();
    for core in [&s.core0, &s.core1] {
        let CpuCore::RiscV(h) = core else {
            unreachable!()
        };
        assert!(h.config().pmp_standard_permissions);
    }
}
