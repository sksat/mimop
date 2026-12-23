use essiun_core::assert_dsl::MemWidth;
use essiun_core::board::BoardSystem;
use essiun_core::board_io::{BoardInput, InputError};
use essiun_core::fault::{DmaBusErrorKind, Fault};

#[test]
fn dma_fault_capabilities_and_idle_rejection() {
    let fault = Fault::DmaBusError {
        channel: 0,
        kind: DmaBusErrorKind::Read,
    };
    let mut board = essiun_rp_pico::PicoSystem::new();
    assert_eq!(board.fault_capabilities().dma_channels, 12);
    assert!(
        matches!(board.inject_fault(&fault), Err(InputError::InvalidArgument(s)) if s == "channel 0 is idle")
    );
    let mut uno = essiun_arduino_uno::ArduinoUnoSystem::new();
    let mut stm = essiun_nucleo_f411re::NucleoF411reSystem::new();
    assert_eq!(uno.fault_capabilities().dma_channels, 0);
    assert_eq!(stm.fault_capabilities().dma_channels, 0);
    assert!(matches!(
        uno.inject_fault(&fault),
        Err(InputError::Unsupported(_))
    ));
    assert!(matches!(
        stm.inject_fault(&fault),
        Err(InputError::Unsupported(_))
    ));
}
use essiun_core::state::SaveState;
use essiun_core::time::Tick;
use std::process::Command;

#[test]
fn pico_fault_capabilities_json() {
    let out = Command::new(env!("CARGO_BIN_EXE_essiun"))
        .args(["faults", "--board", "pico", "--json"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(json["sram"][0]["base"], 0x2000_0000_u64);
    assert_eq!(json["sram"][0]["len"], 0x42000_u64);
    assert_eq!(json["watchdog_reset"], true);
    assert_eq!(json["uart_rx_errors"][0][0], 0);
    assert_eq!(json["uart_rx_errors"][0][1][0], "Framing");
    assert_eq!(json["dma_channels"], 12);
}

#[test]
fn faults_lists_dma_bus_error() {
    let out = Command::new(env!("CARGO_BIN_EXE_essiun"))
        .args(["faults", "--board", "pico2"])
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("dma-bus-error channels 0..15: read, write")
    );
}

#[test]
fn faults_lists_registers_and_canonical_flash() {
    let out = Command::new(env!("CARGO_BIN_EXE_essiun"))
        .args(["faults", "--board", "pico"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("reg-xor core 0: r0"));
    assert!(text.contains("reg-xor core 1: r0"));
    assert!(text.contains("flash-xor FLASH: 0x10000000.."));
}

#[test]
fn input_reg_xor_is_recorded_with_resolved_core() {
    let dir = essiun_testkit::scratch::ScratchDir::new("cli-reg-fault");
    let fw = dir.path().join("loop.bin");
    let input = dir.path().join("reg.toml");
    let record = dir.path().join("record.toml");
    std::fs::write(&fw, [0x01, 0x20, 0xfd, 0xe7]).unwrap();
    std::fs::write(
        &input,
        "version=1\n[[event]]\ntick=2\nfault='reg-xor'\nreg='r0'\nxor=2\n[[event]]\ntick=3\nfault='flash-xor'\naddr=268435712\nxor=1\n",
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_essiun"))
        .args([
            "run",
            fw.to_str().unwrap(),
            "--load-addr",
            "0x20000000",
            "--timeout",
            "8",
            "--input",
            input.to_str().unwrap(),
            "--record-input",
            record.to_str().unwrap(),
            "--trace",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stderr).contains("reg-xor core=0 reg=r0 xor=0x00000002"));
    assert!(String::from_utf8_lossy(&out.stderr).contains("flash-xor addr=0x10000100 xor=0x01"));
    let recorded =
        essiun_wave::input::InputScript::from_toml(&std::fs::read_to_string(record).unwrap())
            .unwrap();
    assert_eq!(
        recorded.events[0].action,
        essiun_wave::input::Action::Fault(Fault::RegXor {
            core: 0,
            reg: "r0".into(),
            xor: 2
        })
    );
    assert_eq!(
        recorded.events[1].action,
        essiun_wave::input::Action::Fault(Fault::FlashXor {
            addr: 0x1000_0100,
            xor: 1
        })
    );
}

fn board_sram_contract<B: BoardSystem + BoardInput + SaveState>(
    mut board: B,
    mut restored: B,
    base: u64,
    len: u64,
    invalid: &[u64],
) {
    let region = &board.fault_capabilities().sram[0];
    assert_eq!((region.base, region.len), (base, len));
    for addr in [region.base, region.base + region.len - 1] {
        let before = board.read_memory(addr, MemWidth::U8).unwrap() as u8;
        board
            .inject_fault(&Fault::SramXor { addr, xor: 0x5a })
            .unwrap();
        assert_eq!(
            board.read_memory(addr, MemWidth::U8),
            Some(u64::from(before ^ 0x5a))
        );
    }
    let bytes = board.save_state().unwrap();
    for &addr in invalid {
        assert!(matches!(
            board.inject_fault(&Fault::SramXor { addr, xor: 1 }),
            Err(InputError::InvalidArgument(_))
        ));
        assert_eq!(board.save_state().unwrap(), bytes);
    }
    assert!(matches!(
        board.inject_fault(&Fault::SramXor {
            addr: region.base,
            xor: 0
        }),
        Err(InputError::InvalidArgument(_))
    ));
    restored.restore_state(&bytes).unwrap();
    assert_eq!(restored.save_state().unwrap(), bytes);
    let limit = Tick(board.current_tick().0 + 10);
    board.run_until(limit);
    restored.run_until(limit);
    assert_eq!(board.save_state().unwrap(), restored.save_state().unwrap());
}

fn board_register_flash_contract<B: BoardSystem + BoardInput + SaveState>(
    mut board: B,
    mut restored: B,
) {
    let caps = board.fault_capabilities();
    assert!(!caps.registers.is_empty());
    assert_eq!(caps.flash.len(), 1);
    let flash = &caps.flash[0];
    let before = board.read_memory(flash.base, MemWidth::U8).unwrap() as u8;
    board
        .inject_fault(&Fault::FlashXor {
            addr: flash.base,
            xor: 1,
        })
        .unwrap();
    assert_eq!(
        board.read_memory(flash.base, MemWidth::U8),
        Some(u64::from(before ^ 1))
    );
    let saved = board.save_state().unwrap();
    restored.restore_state(&saved).unwrap();
    assert_eq!(
        restored.read_memory(flash.base, MemWidth::U8),
        Some(u64::from(before ^ 1))
    );
    for addr in [flash.base + flash.len, u64::MAX] {
        assert!(!caps.supports(&Fault::FlashXor { addr, xor: 1 }));
        assert!(
            board
                .inject_fault(&Fault::FlashXor { addr, xor: 1 })
                .is_err()
        );
    }
    let (core, names) = &caps.registers[0];
    assert!(names.iter().any(|name| name == "r0"));
    assert!(caps.supports(&Fault::RegXor {
        core: *core,
        reg: "r0".into(),
        xor: 1
    }));
    board
        .inject_fault(&Fault::RegXor {
            core: *core,
            reg: "r0".into(),
            xor: 1,
        })
        .unwrap();
    assert!(
        board
            .inject_fault(&Fault::RegXor {
                core: *core,
                reg: "sp".into(),
                xor: 1
            })
            .is_err()
            || names.iter().any(|name| name == "sreg")
    );
}

#[test]
fn all_boards_register_and_flash_contract() {
    board_register_flash_contract(
        essiun_rp_pico::PicoSystem::new(),
        essiun_rp_pico::PicoSystem::new(),
    );
    board_register_flash_contract(
        essiun_xiao_rp2040::XiaoRp2040System::new(),
        essiun_xiao_rp2040::XiaoRp2040System::new(),
    );
    board_register_flash_contract(
        essiun_rp_pico2::Pico2System::new(),
        essiun_rp_pico2::Pico2System::new(),
    );
    board_register_flash_contract(
        essiun_xiao_rp2350::XiaoRp2350System::new(),
        essiun_xiao_rp2350::XiaoRp2350System::new(),
    );
    board_register_flash_contract(
        essiun_nucleo_f411re::NucleoF411reSystem::new(),
        essiun_nucleo_f411re::NucleoF411reSystem::new(),
    );
    board_register_flash_contract(
        essiun_nucleo_h743zi2::NucleoH743zi2System::new(),
        essiun_nucleo_h743zi2::NucleoH743zi2System::new(),
    );
    board_register_flash_contract(
        essiun_nucleo_h743zi2::NucleoH753ziSystem::new(),
        essiun_nucleo_h743zi2::NucleoH753ziSystem::new(),
    );
}

#[test]
fn avr_flash_is_program_memory_and_survives_restore() {
    let mut board = essiun_arduino_uno::ArduinoUnoSystem::new();
    let before = board.save_state().unwrap();
    board
        .inject_fault(&Fault::FlashXor { addr: 0, xor: 1 })
        .unwrap();
    let bytes = board.save_state().unwrap();
    assert_ne!(bytes, before);
    let mut restored = essiun_arduino_uno::ArduinoUnoSystem::new();
    restored.restore_state(&bytes).unwrap();
    assert_eq!(restored.save_state().unwrap(), bytes);
    assert!(
        board
            .inject_fault(&Fault::RegXor {
                core: 0,
                reg: "sp".into(),
                xor: 1
            })
            .is_ok()
    );
}

#[test]
fn all_boards_accept_only_declared_sram() {
    board_sram_contract(
        essiun_rp_pico::PicoSystem::new(),
        essiun_rp_pico::PicoSystem::new(),
        0x2000_0000,
        0x42000,
        &[0, 0x1000_0000, 0x4000_0000, 0x2004_2000, u64::MAX],
    );
    board_sram_contract(
        essiun_xiao_rp2040::XiaoRp2040System::new(),
        essiun_xiao_rp2040::XiaoRp2040System::new(),
        0x2000_0000,
        0x42000,
        &[0, 0x1000_0000, 0x4000_0000, 0x2004_2000],
    );
    board_sram_contract(
        essiun_rp_pico2::Pico2System::new(),
        essiun_rp_pico2::Pico2System::new(),
        0x2000_0000,
        0x82000,
        &[0, 0x1000_0000, 0x4000_0000, 0x2008_2000],
    );
    board_sram_contract(
        essiun_xiao_rp2350::XiaoRp2350System::new(),
        essiun_xiao_rp2350::XiaoRp2350System::new(),
        0x2000_0000,
        0x82000,
        &[0, 0x1000_0000, 0x4000_0000, 0x2008_2000],
    );
    board_sram_contract(
        essiun_arduino_uno::ArduinoUnoSystem::new(),
        essiun_arduino_uno::ArduinoUnoSystem::new(),
        0x100,
        0x800,
        &[0, 0xff, 0x900, 0x1000],
    );
    board_sram_contract(
        essiun_nucleo_f411re::NucleoF411reSystem::new(),
        essiun_nucleo_f411re::NucleoF411reSystem::new(),
        0x2000_0000,
        0x20000,
        &[0, 0x0800_0000, 0x4000_0000, 0x2002_0000],
    );
    board_sram_contract(
        essiun_nucleo_h743zi2::NucleoH743zi2System::new(),
        essiun_nucleo_h743zi2::NucleoH743zi2System::new(),
        0x2000_0000,
        0x20000,
        &[0x10000, 0x0800_0000, 0x4000_0000, 0x2002_0000],
    );
    board_sram_contract(
        essiun_nucleo_h743zi2::NucleoH753ziSystem::new(),
        essiun_nucleo_h743zi2::NucleoH753ziSystem::new(),
        0x2000_0000,
        0x20000,
        &[0x10000, 0x0800_0000, 0x4000_0000, 0x2002_0000],
    );
}

#[test]
fn raw_firmware_observes_timed_fault_and_recorded_replay() {
    let dir = essiun_testkit::scratch::ScratchDir::new("cli-fault");
    let fw = dir.path().join("loop.bin");
    let input = dir.path().join("fault.toml");
    let record = dir.path().join("record.toml");
    std::fs::write(&fw, [0x01, 0x20, 0xfd, 0xe7]).unwrap();
    std::fs::write(
        &input,
        "version=1\n[[event]]\ntick=2\nfault='sram-xor'\naddr=536870912\nxor=2\n",
    )
    .unwrap();
    let run = |script: &std::path::Path, record_path: Option<&std::path::Path>| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_essiun"));
        command.args([
            "check",
            fw.to_str().unwrap(),
            "--load-addr",
            "0x20000000",
            "--timeout",
            "12",
            "--assert",
            "r0 == 3",
            "--input",
            script.to_str().unwrap(),
        ]);
        if let Some(path) = record_path {
            command.args(["--record-input", path.to_str().unwrap()]);
        }
        command.output().unwrap()
    };
    let first = run(&input, Some(&record));
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let text = std::fs::read_to_string(&record).unwrap();
    assert!(text.contains("sram-xor"));
    let parsed = essiun_wave::input::InputScript::from_toml(&text).unwrap();
    assert_eq!(parsed.events[0].at, essiun_wave::input::At::Tick(2));
    let second = run(&record, None);
    assert!(
        second.status.success(),
        "{}",
        String::from_utf8_lossy(&second.stderr)
    );
    let direct = Command::new(env!("CARGO_BIN_EXE_essiun"))
        .args([
            "run",
            fw.to_str().unwrap(),
            "--load-addr",
            "0x20000000",
            "--timeout",
            "12",
            "--input",
            input.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        direct.status.success(),
        "{}",
        String::from_utf8_lossy(&direct.stderr)
    );
}

#[test]
fn run_verbose_reports_applied_fault_once() {
    let dir = essiun_testkit::scratch::ScratchDir::new("cli-fault-verbose");
    let fw = dir.path().join("loop.bin");
    let input = dir.path().join("fault.toml");
    std::fs::write(&fw, [0x01, 0x20, 0xfd, 0xe7]).unwrap();
    std::fs::write(
        &input,
        "version=1\n[[event]]\ntick=2\nfault='sram-xor'\naddr=536871168\nxor=1\n",
    )
    .unwrap();
    for flag in ["--verbose", "--trace"] {
        let output = Command::new(env!("CARGO_BIN_EXE_essiun"))
            .args([
                "run",
                fw.to_str().unwrap(),
                "--load-addr",
                "0x20000000",
                "--timeout",
                "12",
                "--input",
                input.to_str().unwrap(),
                flag,
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(
            stderr
                .matches("fault applied at tick 2: sram-xor addr=0x20000100 xor=0x01")
                .count(),
            1,
            "{stderr}"
        );
    }
}
