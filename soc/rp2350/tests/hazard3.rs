use mimop::{board::RegValue, state::SaveState, time::Tick};
use mimop_rp2350::system::{Arch, CpuCore, Rp2350System};
use mimop_testkit::hazard3::assemble;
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
        assert!(s.batched_ticks() > 0);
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
fn step_one_moves_dma_data_through_usb_dpram() {
    use mimop_rp_common::write_kind::WriteKind;
    let Some(mut s) = load(RAM, "nop\nnop") else {
        return;
    };
    let src = RAM + 0x100;
    let dst = RAM + 0x104;
    let usb = 0x5010_0000;
    s.bus.sram_mut().write32(src, 0x1234_abcd);
    for (read, write) in [(src, usb), (usb, dst)] {
        for (offset, value) in [
            (0, read),
            (4, write),
            (8, 1),
            (12, 1 | (2 << 2) | (63 << 17)),
        ] {
            s.dma.write_reg(offset, value, WriteKind::Normal);
        }
        assert!(s.step_one());
        assert_eq!(s.dma.read_reg(12) >> 29, 0);
    }
    assert_eq!(s.bus.sram().read32(dst), Some(0x1234_abcd));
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
        ("li t0,0x7df6\nlhu a0,0(t0)", "ROM"),
        ("jalr zero,128(zero)", "ROM"),
        ("ecall", "mcause=11"),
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
fn debug_reset_and_second_hart() {
    let Some(mut s) = load(RAM, "nop") else {
        return;
    };
    s.debug_reset();
    assert!(s.halt_reason().unwrap().contains("debug"));
    let Some(mut s) = load(RAM, "nop") else {
        return;
    };
    s.launch_core1(RAM, 0, 0);
    assert!(s.core1_is_running());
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
fn dma_tie_and_return() {
    let Some(mut s) = load(
        RAM,
        "la t0,handler
csrw mtvec,t0
li t0,0xc000000
csrw 0xbe0,t0
li t0,2048
csrw mie,t0
li t0,0x50000000
li t1,1
sw t1,0x404(t0)
sw t1,0x414(t0)
sw t1,0x418(t0)
sw t1,0x408(t0)
csrsi mstatus,8
li a2,42
j .
.balign 4
handler:
csrr a0,0xbe4
sw zero,0x408(t0)
csrr a1,0xbe4
sw zero,0x418(t0)
mret",
    ) else {
        return;
    };
    for _ in 0..32 {
        assert!(s.step_one());
        if s.cpu_registers().get("a0") == Some(RegValue::U32(40)) {
            break;
        }
    }
    reg(&s, "a0", 40);
    let mut other = Rp2350System::new();
    other.restore_state(&s.save_state().unwrap()).unwrap();
    for sys in [&mut s, &mut other] {
        sys.run_until(Tick(80));
        reg(sys, "a1", 44);
        reg(sys, "a2", 42);
    }
}
#[test]
fn watchdog_and_core1_release_restart_selected_processor() {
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
        assert!(!s.is_halted(), "{:?}", s.halt_reason());
        assert!(!s.core1_is_running());
        if reason == "ROM" {
            reg(&s, "pc", RAM);
        }
    }
}

#[test]
fn handled_fault_resumes_at_mepc() {
    for (instruction, cause) in [
        (".word 0xffffffff", 2),
        ("ebreak", 3),
        ("lw a0,1(zero)", 4),
        ("lw a0,0(t2)", 5),
        ("sw zero,1(zero)", 6),
        ("sw zero,0(t2)", 7),
        ("ecall", 11),
    ] {
        let Some(elf) = assemble(
            RAM,
            &format!(
                ".option norvc
 li t2,0xe0000000
 la t0,handler
 csrw mtvec,t0
 {instruction}
 li a0,42
 j done
 handler: csrr a1,mcause
 csrr t1,mepc
 addi t1,t1,4
 csrw mepc,t1
 mret
 done:"
            ),
        ) else {
            return;
        };
        let mut stepped = Rp2350System::new();
        let mut run = Rp2350System::new();
        stepped.load_elf(&elf).unwrap();
        run.load_elf(&elf).unwrap();
        for _ in 0..20 {
            assert!(
                stepped.step_one(),
                "{instruction}: {:?}",
                stepped.halt_reason()
            );
        }
        run.run_until(Tick(20));
        reg(&stepped, "a0", 42);
        reg(&stepped, "a1", cause);
        assert_eq!(stepped.save_state().unwrap(), run.save_state().unwrap());
    }
}

#[test]
fn user_exceptions_fetch_the_handler_with_machine_permissions() {
    for (permission, instruction, cause) in [
        (0x18, 0x00000073u32, 1),
        (0x1b, 0x00000073, 8),
        (0x1b, 0x7a002573, 2), // tselect is privileged even on hardware with triggers.
    ] {
        let Some(mut s) = load(
            RAM,
            &format!(
                ".option norvc
 la t0,handler
 csrw mtvec,t0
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
 mret
 handler: csrr a0,mcause
 csrr a1,mepc"
            ),
        ) else {
            return;
        };
        s.bus.xip_mut().load(FLASH, &instruction.to_le_bytes());
        s.run_until(Tick(32));
        assert!(!s.is_halted(), "{:?}", s.halt_reason());
        reg(&s, "a0", cause);
        reg(&s, "a1", FLASH);
    }
}

#[test]
fn undeliverable_illegal_instruction_keeps_original_diagnosis() {
    for (setup, target) in [
        ("", "0x00007ffc"),
        ("li t0,0xe0000000\ncsrw mtvec,t0", "0xe0000000"),
        (
            "li t0,0x40060000\nli t1,0xacce0000\nsw t1,0x18(t0)\nli t0,0x10000000\ncsrw mtvec,t0",
            "0x10000000",
        ),
        (
            "li t0,0x04000003\ncsrw pmpaddr0,t0\nli t0,0x98\ncsrw pmpcfg0,t0\nli t0,0x10000000\ncsrw mtvec,t0",
            "0x10000000",
        ),
    ] {
        let Some(mut s) = load(RAM, &format!("{setup}\n.balign 32\n.word 0xffffffff")) else {
            return;
        };
        s.run_until(Tick(32));
        let msg = s.halt_reason().unwrap();
        let pc = if setup.is_empty() { RAM } else { RAM + 32 };
        for expected in [
            "illegal instruction",
            "mcause=2",
            &format!("pc={pc:#010x}"),
            &format!("mtvec target={target}"),
        ] {
            assert!(msg.contains(expected), "{msg}");
        }
    }
}

#[test]
fn unsupported_trigger_csrs_do_not_reach_firmware() {
    for csr in 0x7a0..=0x7a2 {
        let Some(mut s) = load(
            RAM,
            &format!(
                ".option norvc\nla t0,handler\ncsrw mtvec,t0\ncsrr a0,{csr}\nhandler: li a1,1"
            ),
        ) else {
            return;
        };
        s.run_until(Tick(20));
        assert!(
            s.halt_reason()
                .is_some_and(|msg| msg.contains("trigger") && msg.contains("pc=0x2000000c")),
            "{:?}",
            s.halt_reason()
        );
        reg(&s, "a1", 0);
    }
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
fn peer_sev_wakes_block() {
    let Some(mut s) = load(RAM, ".word 0x2033\nli a0,42") else {
        return;
    };
    s.core1 = CpuCore::Arm(Default::default());
    s.bus.sram_mut().load(RAM + 256, &[0x40, 0xbf, 0xfe, 0xe7]);
    s.launch_core1(RAM + 257, RAM + 4096, 0);
    s.run_until(Tick(4));
    reg(&s, "a0", 42);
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
fn firmware_can_park_at_the_trap_vector() {
    let Some(mut s) = load(
        RAM,
        ".option norvc\nla t0,handler\ncsrw mtvec,t0\necall\nhandler: j handler",
    ) else {
        return;
    };
    s.run_until(Tick(64));
    assert!(!s.is_halted(), "{:?}", s.halt_reason());
    reg(&s, "pc", RAM + 16);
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
    use mimop_rp2350::errata::{ErrataConfig, Override};
    let mut s = Rp2350System::with_errata(
        ErrataConfig::new(mimop_rp2350::errata::REGISTRY.default)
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

#[test]
fn wfi_and_dormant_wait_for_aon() {
    const DORMANT: &str = "li t0,0x400e8000\nli t1,0x636f6d61\nsw t1,16(t0)";
    // An interrupt ends WFI. DORMANT ends only with PWRUP_ON_ALARM (bit 5).
    for (sleep, timer, wakes) in [
        ("wfi", 0x112, true),
        (DORMANT, 0x132, true),
        (DORMANT, 0x112, false),
    ] {
        let Some(mut s) = load(
            FLASH,
            &format!(
                "li t0,0x20000002\ncsrw 0xbe0,t0\nli t0,2048\ncsrw mie,t0\nli t0,0x40100000\nli t1,0x5afe0001\nsw t1,132(t0)\nli t1,0x5afe0002\nsw t1,228(t0)\nli t1,0x5afe0000+{timer}\nsw t1,136(t0)\n{sleep}\nli a0,42"
            ),
        ) else {
            return;
        };
        s.run_until(Tick(100));
        assert!(
            s.is_dormant() || s.is_wfi_sleeping(0),
            "{:?}",
            s.halt_reason()
        );
        let mut restored = s.fork().unwrap();
        s.run_until(Tick(151000));
        while restored.current_tick() < Tick(151000) {
            assert!(restored.step_one(), "{:?}", restored.halt_reason());
        }
        assert_eq!(s.is_dormant(), !wakes);
        if wakes {
            reg(&s, "a0", 42);
        }
        assert_eq!(s.save_state().unwrap(), restored.save_state().unwrap());
    }
}

#[test]
fn p1_alarm_restarts_flash_and_rejects_lost_sram() {
    for base in [FLASH, RAM] {
        let Some(mut s) = load(
            base,
            "li t0,0x40100000
li t1,0x5afe0001
sw t1,132(t0)
li t1,0x5afe0132
sw t1,136(t0)
li t1,0x5afe00f0
sw t1,56(t0)
wfi
li a0,42",
        ) else {
            return;
        };
        s.run_until(Tick(100));
        assert!(s.is_dormant(), "{:?}", s.halt_reason());
        let mut s = s.fork().unwrap();
        s.run_until(Tick(s.sleep_deadline().unwrap()));
        assert_eq!(s.is_halted(), base == RAM, "{:?}", s.halt_reason());
        if base == FLASH {
            reg(&s, "pc", FLASH);
            reg(&s, "a0", 0);
        } else {
            assert!(s.halt_reason().unwrap().contains("lost power"));
        }
    }
}

#[test]
fn powman_irq_reaches_machine_handler() {
    let Some(mut s) = load(
        FLASH,
        "la t0,handler
csrw mtvec,t0
li t0,0x20000002
csrw 0xbe0,t0
li t0,2048
csrw mie,t0
csrsi mstatus,8
li t0,0x40100000
li t1,0x5afe0002
sw t1,232(t0)
j .
.balign 4
handler:
li a0,42
j .",
    ) else {
        return;
    };
    s.run_until(Tick(100));
    reg(&s, "a0", 42);
}

#[test]
fn higher_priority_dma_preempts_handler() {
    let Some(mut s) = load(
        RAM,
        "la t0,handler
csrw mtvec,t0
li t0,0xc000000
csrw 0xbe0,t0
li t0,0x80000002
csrw 0xbe3,t0
li t0,2048
csrw mie,t0
li t0,0x50000000
li t1,1
sw t1,0x404(t0)
sw t1,0x414(t0)
csrsi mstatus,8
sw t1,0x408(t0)
li a2,42
j .
.balign 4
handler:
bnez a0,nested
csrr a0,0xbe4
csrr s0,mepc
csrr s1,mstatus
csrr s2,0xbe5
csrsi mstatus,8
sw t1,0x418(t0)
sw zero,0x408(t0)
csrw 0xbe5,s2
csrw mstatus,s1
csrw mepc,s0
mret
nested:
csrr a1,0xbe4
sw zero,0x418(t0)
mret",
    ) else {
        return;
    };
    s.run_until(Tick(100));
    reg(&s, "a0", 40);
    reg(&s, "a1", 44);
    reg(&s, "a2", 42);
}

#[test]
fn sio_levels_and_timer_wrap() {
    let Some(mut s) = load(
        RAM,
        "li t0,0xd0000000
li t1,1
sw t1,0x188(t0)
sw t1,0x1a0(t0)
csrr a0,mip
li t1,256
sw t1,0x1a0(t0)
csrr a1,mip
sw zero,0x1a4(t0)
li t1,-2
sw t1,0x1b0(t0)
sw zero,0x1b4(t0)
sw zero,0x1b8(t0)
li t1,1
sw t1,0x1bc(t0)
li t1,3
sw t1,0x1a4(t0)
csrr a2,mip
csrr a3,mip
lw a4,0x1b4(t0)
li t1,1
csrrs a5,0xbe1,t1
sw t1,0x18c(t0)
csrrs a6,0xbe1,t1",
    ) else {
        return;
    };
    s.run_until(Tick(50));
    for (name, v) in [
        ("a0", 8),
        ("a1", 0),
        ("a2", 0),
        ("a3", 128),
        ("a4", 1),
        ("a5", (1 << 26) | (1 << 29)),
        ("a6", 1 << 29),
    ] {
        reg(&s, name, v);
    }
    assert_eq!(s.periph.sio_debug_read(1, 0x1bc), u32::MAX);
}

#[test]
fn restore_fifo_launch_and_wake_second_hart() {
    let Some(mut s) = load(
        RAM,
        "j .\n.org 256\n.word 0x2033\ncsrr a0,mhartid\ncsrr a1,mtvec",
    ) else {
        return;
    };
    for word in [0, 0, 1, RAM + 512] {
        s.dispatch_sio_fifo_write_for_test(0, word);
        assert_eq!(s.periph.sio.read(0, 0x58), word);
    }
    let mut other = Rp2350System::new();
    other.restore_state(&s.save_state().unwrap()).unwrap();
    for sys in [&mut s, &mut other] {
        for word in [RAM + 4096, RAM + 256] {
            sys.dispatch_sio_fifo_write_for_test(0, word);
            assert_eq!(sys.periph.sio.read(0, 0x58), word);
        }
        sys.run_until(Tick(6));
        let CpuCore::RiscV(h) = &sys.core1 else {
            panic!()
        };
        assert_eq!(h.pc(), RAM + 260);
        sys.dispatch_sio_fifo_write_for_test(0, 42);
        sys.run_until(Tick(12));
        let CpuCore::RiscV(h) = &sys.core1 else {
            panic!()
        };
        assert_eq!((h.reg(2), h.reg(10), h.reg(11)), (RAM + 4096, 1, RAM + 512));
        assert_eq!(h.irq_levels(), 1 << 25);
    }
}

#[test]
fn arm_launches_hart_and_wakes_wfi_with_msip() {
    use mimop_rp2350::system::ArchSel;
    let Some(code) = load(RAM, "csrsi mie,8\nwfi\nli a0,42") else {
        return;
    };
    let mut s = Rp2350System::with_arch(ArchSel {
        core0: Arch::Arm,
        core1: Arch::RiscV,
    });
    for off in (0..16).step_by(4) {
        s.bus
            .sram_mut()
            .write32(RAM + off, code.bus.sram().read32(RAM + off).unwrap());
    }
    s.bus.sram_mut().load(RAM + 256, &[0xfe, 0xe7]);
    let CpuCore::Arm(cpu) = &mut s.core0 else {
        panic!()
    };
    cpu.reg.set_pc(RAM + 256);
    s.launch_core1(RAM, RAM + 4096, RAM);
    s.run_until(Tick(8));
    s.signal_event(1);
    s.run_until(Tick(12));
    let CpuCore::RiscV(h) = &s.core1 else {
        panic!()
    };
    assert_eq!(h.reg(10), 0);
    s.periph.sio.write(0, 0x1a0, 2);
    s.run_until(Tick(20));
    let CpuCore::RiscV(h) = &s.core1 else {
        panic!()
    };
    assert_eq!(h.reg(10), 42);
}

#[test]
fn processor_reset_discards_partial_launch() {
    let Some(mut s) = load(RAM, "li t0,0x40018000\nli t1,0x1000000\nsw t1,8(t0)") else {
        return;
    };
    s.run_until(Tick(10));
    for word in [0, 0, 1, RAM, RAM + 4096] {
        s.dispatch_sio_fifo_write_for_test(0, word);
        s.periph.sio.read(0, 0x58);
    }
    s.inject_watchdog_reset();
    s.dispatch_sio_fifo_write_for_test(0, RAM);
    assert!(!s.core1_is_running());
    assert_eq!(s.periph.sio.read(0, 0x58), 0);
}

#[test]
fn rom_lookup_chip_info_and_unknown_function() {
    let Some(mut s) = load(
        RAM,
        "li t0,0x7dfa
lhu s0,0(t0)
li a0,0x5347
li a1,1
jalr s0
mv t0,a0
li a0,0x20004000
li a1,4
li a2,1
jalr t0
mv a3,a0
li a0,0xffff
li a1,1
jalr s0
li a4,42
1: j 1b",
    ) else {
        return;
    };
    s.run_until(Tick(80));
    reg(&s, "a3", 4);
    assert_eq!(s.bus.sram().read32(RAM + 0x4000), Some(1));
    reg(&s, "a0", 0);
    reg(&s, "a4", 42);
}

#[test]
fn simultaneous_soft_irq_set_wins_and_wfi_dispatches() {
    let Some(mut s) = load(
        RAM,
        "la t0,handler
csrw mtvec,t0
csrsi mie,8
csrsi mstatus,8
wfi
li a1,42
j .
.balign 4
handler:
csrr a0,mcause
li t0,0xd0000000
li t1,256
sw t1,0x1a0(t0)
mret",
    ) else {
        return;
    };
    s.run_until(Tick(20));
    assert!(s.is_wfi_sleeping(0));
    s.periph.sio.write(0, 0x1a0, 1);
    s.periph.sio.write(1, 0x1a0, 256);
    assert_eq!(s.periph.sio_debug_read(1, 0x1a0), 0x101);
    s.run_until(Tick(40));
    reg(&s, "a0", 0x80000003);
    reg(&s, "a1", 42);
    assert_eq!(s.periph.sio_debug_read(1, 0x1a0), 0);
}

#[test]
fn reference_timer_phase_survives_restore() {
    let Some(mut s) = load(RAM, "nop") else {
        return;
    };
    s.run_until(Tick(149));
    let mut other = Rp2350System::new();
    other.restore_state(&s.save_state().unwrap()).unwrap();
    for sys in [&mut s, &mut other] {
        assert_eq!(sys.periph.sio_debug_read(0, 0x1a4), 13);
        assert_eq!(sys.periph.sio_debug_read(0, 0x1b0), 0);
        sys.step_one();
        assert_eq!(sys.periph.sio_debug_read(1, 0x1b0), 1);
    }
}

// RP2350 §§3.8.6.3.1, 6.5.2 and MSLEEP table 433. Only deep h3.block drops the clock request.
#[test]
fn sleep_masks_distinguish_pipeline_stall() {
    for (instruction, msleep, gated) in [
        ("wfi", 0, true),
        ("slt zero,zero,zero", 1, false),
        ("slt zero,zero,zero", 5, true),
    ] {
        let Some(mut s) = load(
            FLASH,
            &format!(
                "li t0,{msleep}\ncsrw 0xbf0,t0\nli t0,0x40010000\nsw zero,180(t0)\n{instruction}\nj ."
            ),
        ) else {
            return;
        };
        s.run_until(Tick(300));
        assert_eq!(
            s.periph.sysctrl.clocks.read(0xbc, 300),
            if gated { 0 } else { u32::MAX },
            "{:?}",
            s.halt_reason()
        );
    }
}

// RP2350 §§6.5.2 and 8.1.3.5. Only REF_TICKS and TIMER0 run between WFI and the alarm.
#[test]
fn gated_wfi_matches_steps_across_restore() {
    let Some(mut reference) = load(
        FLASH,
        "li t0,0x40010000
sw zero,180(t0)
li t1,0xa0000
sw t1,184(t0)
li t0,0x10000
csrw 0xbe0,t0
li t0,2048
csrw mie,t0
li t0,0x400b0000
li t1,1
sw t1,64(t0)
li t1,20
sw t1,16(t0)
wfi
li a0,42
j .",
    ) else {
        return;
    };
    reference.run_until(Tick(100));
    assert!(reference.is_wfi_sleeping(0));
    let mut fast = Rp2350System::new();
    fast.restore_state(&reference.save_state().unwrap())
        .unwrap();
    let mut seed = 17_u32;
    while reference.current_tick.0 < 3100 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let end = Tick(reference.current_tick.0 + 1 + u64::from(seed % 571));
        while reference.current_tick < end {
            assert!(reference.step_one());
        }
        fast.run_until(end);
        assert!(
            reference.save_state().unwrap() == fast.save_state().unwrap(),
            "at {end:?}"
        );
    }
    reg(&fast, "a0", 42);
}

// RP2350 D.6.4, A2/A3/A4. A hardware trigger suppresses rd and PC updates.
#[test]
fn e29_trigger() {
    use mimop::debug::DebugMachine;
    use mimop_rp2350::{errata::*, system::ArchSel};
    for rev in REGISTRY.revisions {
        for on in [true, false] {
            let c = ErrataConfig::new(REGISTRY.variant(rev, "QFN60").unwrap()).with_override(
                "RP2350-E29",
                if on {
                    Override::ForceOn
                } else {
                    Override::ForceOff
                },
            );
            let mut s = Rp2350System::with_arch_and_errata(
                ArchSel {
                    core0: Arch::RiscV,
                    core1: Arch::RiscV,
                },
                c,
            )
            .unwrap();
            s.put(0, 10, 7);
            s.put(0, 11, 42);
            s.hardware_breakpoint(0, 0x340515f3);
            assert_eq!(s.reg(0, 0x340), Some(if on { 7 } else { 0 }));
            assert_eq!(s.reg(0, 11), Some(42));
        }
    }
}

#[test]
fn rom_function_without_the_image_stops_with_its_name() {
    let Some(mut s) = load(
        RAM,
        "li t0,0x7dfa
lhu s0,0(t0)
li a0,0x5047
li a1,1
jalr s0
jalr a0",
    ) else {
        return;
    };
    s.run_until(Tick(80));
    let reason = s.halt_reason().unwrap_or_default();
    assert!(
        reason.contains("get_partition_table_info needs the ROM image"),
        "{reason}"
    );
}

// §3.1.1. User mode reaches the Non-secure SIO: its own spinlocks and the GPIOs that
// ACCESSCTRL gives it, but not the platform timer. TMDS belongs to one bank at a time.
#[test]
fn user_mode_uses_the_nonsecure_sio() {
    let Some(mut s) = load(
        RAM,
        "
 la t0,handler
 csrw mtvec,t0
 li t0,0x40060000
 li t1,2
 sw t1,12(t0)
 li s0,0xd0000000
 lw a0,0x100(s0)
 li t1,3
 sw t1,0x18(s0)
 li t1,1<<28
 sw t1,0x1c0(s0)
 sw zero,0x1c4(s0)
 lw a1,0x1cc(s0)
 li t1,1<<5
 sw t1,0x190(s0)
 li t0,0x3fffffff
 csrw pmpaddr0,t0
 li t0,31
 csrw pmpcfg0,t0
 li t1,0xacce00ff
 li t0,0x40060000
 sw t1,0x1c(t0)
 sw t1,0x20(t0)
 sw t1,0x24(t0)
 sw t1,0x28(t0)
 la t0,user
 csrw mepc,t0
 csrw mstatus,zero
 mret
user:
 lw a2,0x104(s0)
 lw a3,0x5c(s0)
 lw a4,0x10(s0)
 sw zero,0x1c4(s0)
 lw a5,0x1cc(s0)
 lw a6,0x1b0(s0)
 li t0,0xd0020000
 lw t1,0x5c(t0)
handler:
 csrr a7,mcause
 lw s1,0x5c(s0)
 j .",
    ) else {
        return;
    };
    s.run_until(Tick(200));
    assert!(!s.is_halted(), "{:?}", s.halt_reason());
    for (name, value) in [
        ("a0", 1),
        ("a1", 0x1004_0100),
        ("a2", 2),
        ("a3", 2),
        ("a4", 2),
        ("a5", 0x3fff_ffff),
        ("a6", 0),
        ("a7", 5),
        ("s1", 1),
    ] {
        reg(&s, name, value);
    }
}
