use essiun_core::assert_dsl::MemWidth;
use essiun_core::time::Tick;
use essiun_rp_common::write_kind::WriteKind;
use essiun_rp2350::leniency::Leniency;
use essiun_rp2350::sysctrl;
use essiun_rp2350::system::{CpuCore, Rp2350System};

const BASE: u32 = 0x2000_0000;

fn instruction(sys: &mut Rp2350System, halfword: u16, address: u32, value: u32) -> u32 {
    sys.bus.sram_mut().load(BASE, &halfword.to_le_bytes());
    let CpuCore::Arm(cpu) = &mut sys.core0 else {
        unreachable!()
    };
    cpu.reg.set_pc(BASE);
    cpu.reg.set_sp_main(0x2008_0000);
    cpu.reg.r[0] = address;
    cpu.reg.r[1] = value;
    assert!(sys.step_one(), "MMIO halted: {:?}", sys.halt_reason());
    let CpuCore::Arm(cpu) = &sys.core0 else {
        unreachable!()
    };
    cpu.reg.r[1]
}

fn write(sys: &mut Rp2350System, addr: u32, value: u32) {
    instruction(sys, 0x6001, addr, value); // STR r1, [r0]
}

fn read(sys: &mut Rp2350System, addr: u32) -> u32 {
    instruction(sys, 0x6801, addr, 0) // LDR r1, [r0]
}

fn half_speed_clk_ref(sys: &mut Rp2350System, now: u64) {
    sysctrl::write(&mut sys.periph, 0x4001_0030, 2, WriteKind::Normal, now);
    sysctrl::write(
        &mut sys.periph,
        0x4001_0034,
        2 << 16,
        WriteKind::Normal,
        now,
    );
}

#[test]
fn watchdog_expires_on_clk_ref_scaled_tick_grid() {
    let mut sys = Rp2350System::new();
    sys.bus.sram_mut().load(BASE, &0xe7feu16.to_le_bytes());
    let CpuCore::Arm(cpu) = &mut sys.core0 else {
        unreachable!()
    };
    cpu.reg.set_pc(BASE);
    cpu.reg.set_sp_main(0x2008_0000);
    let armed_at = 100;
    half_speed_clk_ref(&mut sys, armed_at);
    sysctrl::write(
        &mut sys.periph,
        0x4010_8034,
        12,
        WriteKind::Normal,
        armed_at,
    );
    sysctrl::write(&mut sys.periph, 0x4010_8030, 1, WriteKind::Set, armed_at);
    sysctrl::write(
        &mut sys.periph,
        0x400d_8004,
        10,
        WriteKind::Normal,
        armed_at,
    );
    sysctrl::write(
        &mut sys.periph,
        0x400d_8000,
        1 << 30,
        WriteKind::Set,
        armed_at,
    );
    assert_eq!(
        sys.periph.sysctrl.watchdog.watchdog_deadline(),
        armed_at + 3000
    );
    assert!(!sys.leniencies().contains(&Leniency::TickRateFixed));
    sys.run_until(Tick(armed_at + 3000));
    assert!(!sys.is_halted(), "{:?}", sys.halt_reason());
    assert_eq!(sys.periph.sysctrl.watchdog.read(8, armed_at + 3000), 0);
    sys.run_until(Tick(armed_at + 3001));
    assert_eq!(sys.current_tick, Tick(armed_at + 3001));
    assert!(!sys.is_halted());
    assert_eq!(sys.periph.sysctrl.watchdog.read(8, armed_at + 3001), 1);
}

#[test]
fn tick_rate_leniency_tracks_timer_generator_rate() {
    let mut slow = Rp2350System::new();
    half_speed_clk_ref(&mut slow, 0);
    sysctrl::write(&mut slow.periph, 0x4010_801c, 12, WriteKind::Normal, 0);
    sysctrl::write(&mut slow.periph, 0x4010_8018, 1, WriteKind::Normal, 0);
    assert!(slow.leniencies().contains(&Leniency::TickRateFixed));

    let mut nominal = Rp2350System::new();
    half_speed_clk_ref(&mut nominal, 0);
    sysctrl::write(&mut nominal.periph, 0x4010_801c, 6, WriteKind::Normal, 0);
    sysctrl::write(&mut nominal.periph, 0x4010_8018, 1, WriteKind::Normal, 0);
    assert!(!nominal.leniencies().contains(&Leniency::TickRateFixed));
}

#[test]
fn sdk_style_thumb_firmware_completes_clock_startup() {
    let Some(elf) =
        essiun_testkit::firmware::build_m33_asm(env!("CARGO_MANIFEST_DIR"), "sysctrl_sdk")
    else {
        essiun_testkit::toolchain::require_toolchain_or_skip(
            "arm-none-eabi toolchain not available",
        );
        return;
    };
    let mut sys = Rp2350System::new();
    sys.load_elf(&elf).expect("ELF load");
    let marker = |s: &Rp2350System| s.read_memory_u64(0x2000_1000, MemWidth::U32).unwrap_or(0);
    for _ in 0..100 {
        if marker(&sys) >= 1 {
            break;
        }
        assert!(sys.step_one(), "startup halted: {:?}", sys.halt_reason());
    }
    assert_eq!(marker(&sys), 1);
    let enabled_before = sys.current_tick().0;
    for _ in 0..4000 {
        if marker(&sys) >= 2 {
            break;
        }
        assert!(sys.step_one(), "XOSC poll halted: {:?}", sys.halt_reason());
    }
    assert_eq!(marker(&sys), 2);
    let elapsed = sys.current_tick().0 - enabled_before;
    assert!(
        (3200..3300).contains(&elapsed),
        "XOSC stable after {elapsed} ticks"
    );
    for _ in 0..500 {
        if marker(&sys) >= 3 {
            break;
        }
        assert!(
            sys.step_one(),
            "clock sequence halted: {:?}",
            sys.halt_reason()
        );
    }
    assert_eq!(marker(&sys), 3);
    assert_eq!(
        sys.periph.sysctrl.clk_peri_hz(sys.current_tick().0),
        Some(150_000_000)
    );
    sys.periph.uart0.write(0x024, 1);
    sys.periph.uart0.write(0x02c, 0x60);
    sys.periph.uart0.write(0x030, 0x301);
    assert_eq!(sys.periph.uart0.rx_frame_ticks(), Some(160));
    assert!(!sys.leniencies().contains(&Leniency::UartFallbackClock));
}

#[test]
fn sdk_system_clock_sequence_reaches_uart() {
    let mut sys = Rp2350System::new();
    assert_eq!(sys.periph.uart0.rx_frame_ticks(), None);
    sys.periph.uart0.write(0x030, 0x301);
    assert!(sys.leniencies().contains(&Leniency::UartFallbackClock));
    write(&mut sys, 0x4002_2000, (1 << 14) | (1 << 15));
    write(&mut sys, 0x4002_3000, (1 << 14) | (1 << 15));
    assert_eq!(read(&mut sys, 0x4002_0008) & 0xc000, 0xc000);

    write(&mut sys, 0x4001_0084, 0);
    write(&mut sys, 0x4004_800c, 1);
    write(&mut sys, 0x4004_8000, 0xaa0);
    write(&mut sys, 0x4004_a000, 0x00fa_b000);
    let start = sys.current_tick().0;
    assert_eq!(read(&mut sys, 0x4004_8004) & (1 << 31), 0);
    while sys.current_tick().0 < start + 3200 {
        write(&mut sys, 0x4001_0084, 0);
    }
    assert_ne!(read(&mut sys, 0x4004_8004) & (1 << 31), 0);

    write(&mut sys, 0x4001_303c, 1);
    assert_eq!(read(&mut sys, 0x4001_0044), 1);
    write(&mut sys, 0x4001_3030, 3);
    assert_eq!(read(&mut sys, 0x4001_0038), 1);
    write(&mut sys, 0x4001_0030, 2);
    assert_eq!(read(&mut sys, 0x4001_0038), 4);

    for base in [0x4005_0000, 0x4005_8000] {
        write(&mut sys, base + 8, 125);
        write(&mut sys, base + 4, 0);
        assert_ne!(read(&mut sys, base) & (1 << 31), 0);
        write(&mut sys, base + 12, (5 << 16) | (2 << 12));
    }
    write(&mut sys, 0x4001_003c, 1);
    assert_eq!(read(&mut sys, 0x4001_0044), 2);
    for ctrl in [0x54, 0x60, 0x6c] {
        write(&mut sys, 0x4001_0000 + ctrl + 4, 0x10000);
        write(&mut sys, 0x4001_0000 + ctrl, 1 << 11);
        assert_eq!(read(&mut sys, 0x4001_0000 + ctrl + 8), 1);
    }
    write(&mut sys, 0x4001_004c, 0x0001_0000);
    write(&mut sys, 0x4001_0048, 1 << 11);
    for i in 0..6 {
        let base = 0x4010_8000 + i * 12;
        write(&mut sys, base + 4, 12);
        write(&mut sys, base, 1);
        assert_eq!(read(&mut sys, base) & 2, 2);
    }
    write(&mut sys, 0x4002_3000, 0x1fff_ffff);
    assert_eq!(read(&mut sys, 0x4002_0008), 0x1fff_ffff);
    sys.periph.uart0.write(0x024, 1);
    sys.periph.uart0.write(0x02c, 0x60);
    sys.periph.uart0.write(0x030, 0x301);
    assert_eq!(sys.periph.uart0.rx_frame_ticks(), Some(160));
    let mut snapshots = essiun_rp2350::snapshot::SnapshotRecorder::new();
    snapshots.capture(&sys, "clocked");
    assert_eq!(
        snapshots.find_first("clocked").unwrap().sysctrl,
        sys.periph.sysctrl
    );
}
