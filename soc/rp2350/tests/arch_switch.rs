//! Switching the cores between Arm and RISC-V, datasheet §3.9.
use mimop::time::Tick;
use mimop_rp2350::bootrom::{BootMode, BootRom};
use mimop_rp2350::errata::ErrataConfig;
use mimop_rp2350::system::{Arch, Rp2350System};
use mimop_testkit::hazard3::assemble;

const FLASH: u32 = 0x1000_0000;
const RESULT: u32 = 0x2000_0800;

/// An image with a RISC-V IMAGE_DEF whose code starts at `_start + 32`.
fn image(code: &str) -> Option<Vec<u8>> {
    assemble(
        FLASH,
        &format!(
            ".word 0xffffded3,0x11010142,0x344,_start+32,0x20080100,0x4ff,0,0xab123579
             .option norvc
             .equ ARCHSEL,0x40120158
             .equ WATCHDOG,0x400d8000
             .equ WDSEL,0x40018008
             .equ RESULT,{RESULT:#x}
             {code}"
        ),
    )
}

fn result(s: &Rp2350System, word: u32) -> u32 {
    s.bus.sram().read32(RESULT + 4 * word).unwrap()
}

/// Ends with a watchdog reset of both cores.
const RESTART: &str = "
    li t0,WDSEL
    li t1,(1<<23)|(1<<24)
    sw t1,0(t0)
    li t0,WATCHDOG
    li t1,1<<31
    sw t1,0(t0)
    j .";

fn both_ways(elf: &[u8], run: impl Fn(&mut Rp2350System)) {
    for single in [true, false] {
        let mut s = Rp2350System::new();
        s.load_elf(elf).unwrap();
        if single {
            for _ in 0..2_000 {
                s.step_one();
            }
        } else {
            s.run_until(Tick(2_000));
        }
        run(&mut s);
    }
}

#[test]
fn watchdog_vector_enters_the_selected_architecture() {
    // ldr r0,=RESULT; movs r1,#42; str r1,[r0]; ldr r2,=ARCHSEL_STATUS; ldr r2,[r2]; str r2,[r0,#4]
    let Some(elf) = image(&format!(
        "li t0,ARCHSEL
        lw t1,4(t0)
        li t2,RESULT
        sw t1,8(t2)
        sw zero,0(t0)
        la t1,arm
        ori t1,t1,1
        li t0,WATCHDOG
        sw t1,40(t0)
        li t2,0x4ff83f2d
        xor t1,t1,t2
        sw t1,32(t0)
        li t1,0x20080000
        sw t1,36(t0)
        li t1,0xb007c0d3
        sw t1,28(t0)
        {RESTART}
        .balign 4
        arm: .hword 0x4803,0x212a,0x6001,0x4a03,0x6812,0x6042,0xe7fe,0
        .word RESULT,ARCHSEL+4"
    )) else {
        return;
    };
    both_ways(&elf, |s| {
        assert!(!s.is_halted(), "{:?}", s.halt_reason());
        assert_eq!(s.arch_sel().core0, Arch::Arm);
        assert_eq!(s.arch_sel().core1, Arch::Arm);
        assert_eq!([0, 1, 2].map(|i| result(s, i)), [42, 0, 3]);
    });
}

#[test]
fn boot_rom_returns_to_the_architecture_of_the_image() {
    let Some(elf) = image(&format!(
        "li t0,ARCHSEL
        li t2,RESULT
        lw t1,0(t2)
        addi t1,t1,1
        sw t1,0(t2)
        lw t3,4(t0)
        sw t3,4(t2)
        li t3,2
        beq t1,t3,done
        sw zero,0(t0)
        lw t3,4(t0)
        sw t3,8(t2)
        {RESTART}
        done: j done"
    )) else {
        return;
    };
    both_ways(&elf, |s| {
        assert!(!s.is_halted(), "{:?}", s.halt_reason());
        assert_eq!(s.arch_sel().core0, Arch::RiscV);
        // Writing ARCHSEL alone changes nothing.
        assert_eq!([0, 1, 2].map(|i| result(s, i)), [2, 3, 3]);
    });
}

/// The board as it starts from flash through the real boot ROM.
fn with_boot_rom(elf: &[u8]) -> Option<Rp2350System> {
    let s = with_boot_arch(elf, 0)?;
    assert_eq!(s.arch_sel().core0, Arch::Arm);
    Some(s)
}

/// The same with the `BOOT_ARCH` flag of OTP row `CRIT1`.
fn with_boot_arch(elf: &[u8], boot_arch: u32) -> Option<Rp2350System> {
    let Ok(path) = std::env::var("MIMOP_RP2350_BOOTROM") else {
        eprintln!("skipped: MIMOP_RP2350_BOOTROM is not set");
        return None;
    };
    let rom = BootRom::new(std::fs::read(path).unwrap()).unwrap();
    let mut variant = mimop_rp2350::errata::REGISTRY.default;
    variant.revision = match rom.version() {
        2 => "A2",
        3 => "A3",
        _ => "A4",
    };
    let mut s = Rp2350System::with_errata(ErrataConfig::new(variant)).unwrap();
    for row in 0..8 {
        let otp = &mut s.periph.sysctrl.rom.otp;
        otp.preload_row(0x40 + row, boot_arch << 3);
    }
    s.set_boot_mode(BootMode::RomFlash(rom)).unwrap();
    s.load_elf(elf).unwrap();
    Some(s)
}

/// Runs until the image stores 42 as the first result.
fn finish(s: &mut Rp2350System) {
    for _ in 0..400 {
        let limit = Tick(s.current_tick().0 + 100_000);
        s.run_until(limit);
        if s.is_halted() || result(s, 0) == 42 {
            break;
        }
    }
    assert_eq!(s.halt_reason(), None, "at {:?}", s.current_tick());
    assert_eq!(result(s, 0), 42);
}

#[test]
fn real_boot_rom_switches_to_a_riscv_image() {
    let Some(elf) = image(
        "li t0,ARCHSEL
        lw t1,4(t0)
        li t2,RESULT
        sw t1,4(t2)
        li t1,42
        sw t1,0(t2)",
    ) else {
        return;
    };
    for boot_arch in [0, 1] {
        let Some(mut s) = with_boot_arch(&elf, boot_arch) else {
            return;
        };
        let start = [Arch::Arm, Arch::RiscV][boot_arch as usize];
        assert_eq!(s.arch_sel().core0, start);
        finish(&mut s);
        assert_eq!(s.arch_sel().core0, Arch::RiscV);
        assert_eq!(result(&s, 1), 3);
    }
}

#[test]
fn riscv_rom_functions_agree_with_the_real_boot_rom() {
    let Some(elf) = image(
        r".macro rom reg,a,b
        li a0,(\b<<8)|\a
        li a1,1
        lhu t0,-0x206(s10)
        jalr t0
        mv \reg,a0
        .endm
        .macro copy from,to,dest
        la t0,\from
        la t1,\to
        li t2,\dest
        1: lw t3,0(t0)
        sw t3,0(t2)
        addi t0,t0,4
        addi t2,t2,4
        bltu t0,t1,1b
        .endm
        li s10,0x8000
        li s0,0x20001000
        li s9,RESULT
        rom s1,'O','A'
        li t0,0x1234
        sh t0,0(s0)
        mv a0,s0
        li a1,2
        li a2,0x30400
        jalr s1
        sw a0,4(s9)
        sw zero,0(s0)
        mv a0,s0
        li a1,2
        li a2,0x20400
        jalr s1
        lw t0,0(s0)
        sw t0,8(s9)
        rom s1,'S','S'
        li t0,0x20002000
        sw t0,0(s0)
        li t0,1024
        sw t0,4(s0)
        mv a0,s0
        jalr s1
        sw a0,12(s9)
        mv a0,s0
        jalr s1
        lw t0,0(s0)
        sw t0,16(s9)
        mv a0,s0
        jalr s1
        rom a0,'z','z'
        sw a0,20(s9)
        rom s2,'I','F'
        rom s3,'E','X'
        rom s4,'R','E'
        rom s5,'R','P'
        rom s6,'F','C'
        rom s7,'C','X'
        li t0,0xcafef00d
        sw t0,0(s0)
        copy program,arm,0x20003000
        li t0,0x20003000
        jalr t0
        li t0,0x10010000
        lw t0,0(t0)
        sw t0,24(s9)
        copy arm,end,0x20004000
        rom s1,'R','B'
        li a1,1
        li a2,0x20004001
        li a3,0x20080000
        li a0,0x11d
        jalr s1
        .balign 4
        program: mv s8,ra
        jalr s2
        jalr s3
        li a0,0x10000
        li a1,4096
        li a2,65536
        li a3,0xd8
        jalr s4
        li a0,0x10000
        mv a1,s0
        li a2,256
        jalr s5
        jalr s6
        jalr s7
        jr s8
        .balign 4
        arm: .hword 0x4801,0x212a,0x6001,0xe7fe
        .word RESULT
        end:",
    ) else {
        return;
    };
    let mut direct = Rp2350System::new();
    direct.load_elf(&elf).unwrap();
    for mut s in std::iter::once(direct).chain(with_boot_rom(&elf)) {
        finish(&mut s);
        assert_eq!(s.arch_sel().core0, Arch::Arm);
        let results: Vec<_> = (1..7).map(|i| result(&s, i)).collect();
        assert_eq!(results, [0, 0x1234, 0, 0x2000_2000, 0, 0xcafe_f00d]);
    }
}

/// Core 0 stays a Hazard3 core and starts core 1 in either architecture.
#[test]
fn core1_restarts_in_either_architecture() {
    for arch in [Arch::RiscV, Arch::Arm] {
        let archsel = if arch == Arch::RiscV { 3 } else { 1 };
        let Some(elf) = image(&format!(
            ".equ SIO,0xd0000000
            .equ PSM,0x40018000
            li t0,ARCHSEL
            li t1,{archsel}
            sw t1,0(t0)
            li t0,PSM
            li t1,1<<24
            sw t1,4(t0)
            1: lw t2,4(t0)
            and t2,t2,t1
            beqz t2,1b
            sw zero,4(t0)
            li s0,SIO
            la s1,words
            restart: mv s2,s1
            send: lw a0,0(s2)
            bnez a0,push
            drain: lw t0,0x50(s0)
            andi t0,t0,1
            beqz t0,wake
            lw t0,0x58(s0)
            j drain
            wake: slt x0,x0,x1
            push: lw t0,0x50(s0)
            andi t0,t0,2
            beqz t0,push
            sw a0,0x54(s0)
            slt x0,x0,x1
            pop: lw t0,0x50(s0)
            andi t0,t0,1
            beqz t0,pop
            lw a1,0x58(s0)
            bne a0,a1,restart
            addi s2,s2,4
            la t0,words+24
            bltu s2,t0,send
            li t0,ARCHSEL
            lw t1,4(t0)
            li t2,RESULT
            sw t1,4(t2)
            j .
            .balign 4
            words: .word 0,0,1,0x20000000,0x20041000,{entry}
            riscv: li t0,RESULT
            sw sp,8(t0)
            li t1,42
            sw t1,0(t0)
            j .
            .balign 4
            arm: .hword 0x4802,0x4669,0x6081,0x212a,0x6001,0xe7fe
            .word RESULT",
            entry = if arch == Arch::RiscV {
                "riscv"
            } else {
                "arm+1"
            },
        )) else {
            return;
        };
        let mut direct = Rp2350System::new();
        direct.load_elf(&elf).unwrap();
        for mut s in std::iter::once(direct).chain(with_boot_rom(&elf)) {
            finish(&mut s);
            s.run_until(Tick(s.current_tick().0 + 1_000));
            assert_eq!(s.halt_reason(), None);
            assert_eq!(s.arch_sel().core0, Arch::RiscV);
            assert_eq!(s.arch_sel().core1, arch);
            assert_eq!([1, 2].map(|i| result(&s, i)), [archsel, 0x2004_1000]);
        }
    }
}
