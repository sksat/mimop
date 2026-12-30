use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use mimop_core::board_io::{UartLineConfig, UartParity};
use mimop_record::signal::{SignalKind, Value};
use mimop_record::uart_line::UartLineDecoder;
use mimop_record::vcd::reader::VcdCapture;

fn scratch(name: &str) -> mimop_testkit::scratch::ScratchDir {
    mimop_testkit::scratch::ScratchDir::new(&format!("wave-cli-{name}"))
}
fn firmware(dir: &Path, avr: bool) -> PathBuf {
    let file = dir.join(if avr { "idle-avr.bin" } else { "idle-arm.bin" });
    std::fs::write(
        &file,
        if avr {
            &[0xff, 0xcf][..]
        } else {
            &[0xfe, 0xe7][..]
        },
    )
    .unwrap();
    file
}
fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_mimop"))
        .args(args)
        .output()
        .unwrap()
}
fn tick(capture: &VcdCapture, time: u64) -> u64 {
    (u128::from(time) * capture.timescale_fs * 125_000_000 / 1_000_000_000_000_000) as u64
}
fn build_fixture(name: &str) -> Option<(mimop_testkit::scratch::ScratchDir, PathBuf)> {
    if Command::new("arm-none-eabi-as")
        .arg("--version")
        .output()
        .is_err()
        || Command::new("arm-none-eabi-ld")
            .arg("--version")
            .output()
            .is_err()
    {
        mimop_testkit::toolchain::require_toolchain_or_skip("ARM toolchain unavailable");
        return None;
    }
    let dir = scratch(name);
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let source = root.join("tests/fixtures").join(format!("{name}.s"));
    let obj = dir.join(format!("{name}.o"));
    let elf = dir.join(format!("{name}.elf"));
    let as_out = Command::new("arm-none-eabi-as")
        .args(["-mcpu=cortex-m0plus", "-mthumb"])
        .arg(source)
        .arg("-o")
        .arg(&obj)
        .output()
        .unwrap();
    assert!(
        as_out.status.success(),
        "{}",
        String::from_utf8_lossy(&as_out.stderr)
    );
    let ld_out = Command::new("arm-none-eabi-ld")
        .arg("-T")
        .arg(root.join("../soc/rp2040/tests/firmware/minimal.ld"))
        .arg(obj)
        .arg("-o")
        .arg(&elf)
        .output()
        .unwrap();
    assert!(
        ld_out.status.success(),
        "{}",
        String::from_utf8_lossy(&ld_out.stderr)
    );
    Some((dir, elf))
}

#[test]
fn pico_blink_recording_preserves_state_and_period() {
    let Some((_fw_dir, fw)) = build_fixture("blink_fast") else {
        return;
    };
    let dir = scratch("blink_fast");
    let vcd = dir.join("blink.vcd");
    let plain = run(&[
        "run",
        fw.to_str().unwrap(),
        "--timeout",
        "220tick",
        "--verbose",
    ]);
    let recorded = run(&[
        "run",
        fw.to_str().unwrap(),
        "--timeout",
        "220tick",
        "--verbose",
        "--vcd",
        vcd.to_str().unwrap(),
    ]);
    assert!(
        plain.status.success() && recorded.status.success(),
        "{}",
        String::from_utf8_lossy(&recorded.stderr)
    );
    assert_eq!(plain.stdout, recorded.stdout);
    assert_eq!(plain.stderr, recorded.stderr);
    let capture = VcdCapture::parse(&std::fs::read_to_string(vcd).unwrap()).unwrap();
    let gpio = capture
        .vars
        .iter()
        .position(|v| v.canonical_signal() == Some(SignalKind::Pad(25)))
        .unwrap();
    let edges = capture
        .changes
        .iter()
        .filter(|c| c.var == gpio && c.time > 0)
        .map(|c| tick(&capture, c.time))
        .collect::<Vec<_>>();
    assert!(edges.len() >= 3, "{edges:?}");
    assert_eq!(edges[1] - edges[0], 43);
    assert_eq!(edges[2] - edges[1], 43);
}

#[test]
fn input_observing_firmware_edges_follow_events_and_replay() {
    let Some((_fw_dir, fw)) = build_fixture("input_observer") else {
        return;
    };
    let dir = scratch("input_observer");
    let script = dir.join("events.toml");
    let replay = dir.join("replay.toml");
    let vcd = dir.join("observed.vcd");
    let again = dir.join("again.vcd");
    std::fs::write(&script, "version = 1\n[[event]]\ntick = 100\ngpio = 0\nlevel = 'high'\n[[event]]\ntick = 200\ngpio = 0\nlevel = 'low'\n").unwrap();
    let base = ["--timeout", "250tick", "--vcd-signals", "gpio25,gpio0.in"];
    let mut args = vec!["run", fw.to_str().unwrap()];
    args.extend(base);
    args.extend([
        "--input",
        script.to_str().unwrap(),
        "--vcd",
        vcd.to_str().unwrap(),
        "--record-input",
        replay.to_str().unwrap(),
    ]);
    let out = run(&args);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let bytes = std::fs::read(&vcd).unwrap();
    let capture = VcdCapture::parse(std::str::from_utf8(&bytes).unwrap()).unwrap();
    let gpio = capture
        .vars
        .iter()
        .position(|v| v.canonical_signal() == Some(SignalKind::Pad(25)))
        .unwrap();
    let high = capture
        .changes
        .iter()
        .find(|c| c.var == gpio && tick(&capture, c.time) >= 100 && c.value == Value::V1)
        .unwrap();
    let low = capture
        .changes
        .iter()
        .find(|c| c.var == gpio && tick(&capture, c.time) >= 200 && c.value == Value::V0)
        .unwrap();
    let input = capture
        .vars
        .iter()
        .position(|v| v.canonical_signal() == Some(SignalKind::In(0)))
        .unwrap();
    let input_edges = capture
        .changes
        .iter()
        .filter(|c| c.var == input && c.time > 0)
        .map(|c| tick(&capture, c.time))
        .collect::<Vec<_>>();
    assert_eq!(input_edges, vec![100, 200]);
    assert_eq!(tick(&capture, high.time), 107);
    assert_eq!(tick(&capture, low.time), 207);
    let mut args = vec!["run", fw.to_str().unwrap()];
    args.extend(base);
    args.extend([
        "--input",
        replay.to_str().unwrap(),
        "--vcd",
        again.to_str().unwrap(),
    ]);
    let out = run(&args);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(bytes, std::fs::read(again).unwrap());
}

#[test]
fn input_recording_replays_byte_identical_vcd() {
    let dir = scratch("replay");
    let fw = firmware(dir.path(), false);
    let script = dir.join("input.toml");
    let recorded = dir.join("recorded.json");
    let first = dir.join("first.vcd");
    let second = dir.join("second.vcd");
    std::fs::write(&script, "version = 1\n[[event]]\ntick = 0\ngpio = 0\nlevel = 'high'\n[[event]]\ntick = 5\ngpio = 0\nlevel = 'release'\n").unwrap();
    let common = [
        "--load-addr",
        "0x20000000",
        "--timeout",
        "10tick",
        "--vcd-signals",
        "gpio0.in",
    ];
    let mut args = vec!["run", fw.to_str().unwrap()];
    args.extend(common);
    args.extend([
        "--input",
        script.to_str().unwrap(),
        "--vcd",
        first.to_str().unwrap(),
        "--record-input",
        recorded.to_str().unwrap(),
    ]);
    let out = run(&args);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let vcd = std::fs::read(&first).unwrap();
    assert!(String::from_utf8_lossy(&vcd).contains("$dumpvars\n1!"));
    let capture = VcdCapture::parse(std::str::from_utf8(&vcd).unwrap()).unwrap();
    assert_eq!(capture.vars[0].canonical_signal(), Some(SignalKind::In(0)));
    assert!(capture.changes.iter().any(|c| c.value == Value::Z));
    let mut args = vec!["run", fw.to_str().unwrap()];
    args.extend(common);
    args.extend([
        "--input",
        recorded.to_str().unwrap(),
        "--vcd",
        second.to_str().unwrap(),
    ]);
    let out = run(&args);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(vcd, std::fs::read(second).unwrap());
}

#[test]
fn mapped_stimulus_matches_input_script() {
    let dir = scratch("stimulus");
    let fw = firmware(dir.path(), false);
    let script = dir.join("input.toml");
    let direct = dir.join("direct.vcd");
    let mapped = dir.join("mapped.vcd");
    std::fs::write(&script, "version = 1\n[[event]]\ntick = 0\ngpio = 0\nlevel = 'high'\n[[event]]\ntick = 5\ngpio = 0\nlevel = 'low'\n").unwrap();
    let base = [
        "--load-addr",
        "0x20000000",
        "--timeout",
        "10tick",
        "--vcd-signals",
        "gpio0.in",
    ];
    let mut args = vec!["run", fw.to_str().unwrap()];
    args.extend(base);
    args.extend([
        "--input",
        script.to_str().unwrap(),
        "--vcd",
        direct.to_str().unwrap(),
    ]);
    let out = run(&args);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/gpio0.vcd");
    let mut args = vec!["run", fw.to_str().unwrap()];
    args.extend(base);
    args.extend([
        "--stimulus",
        fixture.to_str().unwrap(),
        "--stimulus-map",
        "input=gpio0",
        "--vcd",
        mapped.to_str().unwrap(),
    ]);
    let out = run(&args);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stderr).contains("input -> gpio0"));
    assert_eq!(
        std::fs::read(direct).unwrap(),
        std::fs::read(mapped).unwrap()
    );
}

#[test]
fn arduino_d_label_and_adc_are_accepted() {
    let dir = scratch("avr");
    let fw = firmware(dir.path(), true);
    let script = dir.join("input.toml");
    let vcd = dir.join("avr.vcd");
    std::fs::write(&script, "version = 1\n[[event]]\ntick = 0\ngpio = 'D13'\nlevel = 'high'\n[[event]]\ntick = 1\nadc = 0\nvolts = 1.0\n").unwrap();
    let out = run(&[
        "run",
        fw.to_str().unwrap(),
        "--board",
        "arduino-uno",
        "--load-addr",
        "0",
        "--timeout",
        "5tick",
        "--input",
        script.to_str().unwrap(),
        "--vcd",
        vcd.to_str().unwrap(),
        "--vcd-signals",
        "gpio5.in",
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&std::fs::read(vcd).unwrap()).contains("$dumpvars\n1!"));
}

#[test]
fn debugger_rejects_wave_options_before_starting() {
    let out = run(&["run", "missing.elf", "--gdb", "1234", "--vcd", "out.vcd"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("cannot be combined"));
}

#[test]
fn check_accepts_wave_inputs_before_assertions() {
    let dir = scratch("check");
    let fw = firmware(dir.path(), false);
    let script = dir.join("events.toml");
    let vcd = dir.join("check.vcd");
    std::fs::write(
        &script,
        "version = 1\n[[event]]\ntick = 0\ngpio = 0\nlevel = 'high'\n",
    )
    .unwrap();
    let out = run(&[
        "check",
        fw.to_str().unwrap(),
        "--load-addr",
        "0x20000000",
        "--timeout",
        "10tick",
        "--input",
        script.to_str().unwrap(),
        "--vcd",
        vcd.to_str().unwrap(),
        "--assert",
        "tick == 10",
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(std::fs::read(vcd).unwrap().starts_with(b"$version"));
}

#[test]
fn unsupported_and_unknown_actions_fail_before_run() {
    let dir = scratch("errors");
    let fw = firmware(dir.path(), false);
    let script = dir.join("event.toml");
    for (event, needle) in [
        ("gpio = 'NO_SUCH_PIN'\nlevel = 'high'", "unknown pin"),
        ("uart = 2\ntext = 'X'", "unsupported action"),
    ] {
        std::fs::write(
            &script,
            format!("version = 1\n[[event]]\ntick = 0\n{event}\n"),
        )
        .unwrap();
        let out = run(&[
            "run",
            fw.to_str().unwrap(),
            "--load-addr",
            "0x20000000",
            "--input",
            script.to_str().unwrap(),
        ]);
        assert_eq!(out.status.code(), Some(2));
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("source 2 event 1") && stderr.contains(needle),
            "{stderr}"
        );
    }
}

#[test]
fn run_input_reset_restarts_rp2040_and_avr_boards_and_rejects_others() {
    let Some((_fw_dir, fw)) = build_fixture("reset_banner") else {
        return;
    };
    let dir = scratch("reset-event");
    let script = dir.join("reset.toml");
    std::fs::write(
        &script,
        "version = 1\n[[event]]\nt = '300us'\nreset = true\n",
    )
    .unwrap();
    for board in ["pico", "xiao-rp2040"] {
        let out = run(&[
            "run",
            fw.to_str().unwrap(),
            "--board",
            board,
            "--input",
            script.to_str().unwrap(),
            "--timeout",
            "200000tick",
        ]);
        assert!(
            out.status.success(),
            "{board}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(out.stdout, b"B\nB\n", "{board}");
    }
    if let Some(avr_elf) =
        mimop_testkit::firmware::build_avr_asm(env!("CARGO_MANIFEST_DIR"), "uart_hello")
    {
        let avr_fw = dir.join("uart_hello.elf");
        std::fs::write(&avr_fw, avr_elf).unwrap();
        let out = run(&[
            "run",
            avr_fw.to_str().unwrap(),
            "--board",
            "arduino-uno",
            "--input",
            script.to_str().unwrap(),
            "--timeout",
            "200000tick",
        ]);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(out.stdout, b"Hello\nHello\n");
    } else {
        mimop_testkit::toolchain::require_toolchain_or_skip("AVR toolchain unavailable");
    }
    for board in ["pico2", "xiao-rp2350"] {
        let out = run(&[
            "run",
            fw.to_str().unwrap(),
            "--board",
            board,
            "--input",
            script.to_str().unwrap(),
        ]);
        assert_eq!(out.status.code(), Some(2), "{board}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("unsupported action"),
            "{board}"
        );
    }
}

#[test]
fn gpio_in_is_recorded_after_firmware_load() {
    let dir = scratch("gpio-in");
    let fw = firmware(dir.path(), false);
    let vcd = dir.join("gpio.vcd");
    let script = dir.join("applied.toml");
    let out = run(&[
        "run",
        fw.to_str().unwrap(),
        "--load-addr",
        "0x20000000",
        "--timeout",
        "3tick",
        "--gpio-in",
        "1",
        "--vcd",
        vcd.to_str().unwrap(),
        "--vcd-signals",
        "gpio0.in,gpio1.in",
        "--record-input",
        script.to_str().unwrap(),
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    // --gpio-in sets the whole input word: zero bits are driven low, not released.
    assert!(String::from_utf8_lossy(&std::fs::read(vcd).unwrap()).contains("$dumpvars\n1!\n0\""));
    let applied =
        mimop_record::input::InputScript::from_toml(&std::fs::read_to_string(script).unwrap())
            .unwrap();
    assert_eq!(applied.events.len(), 30, "one event per RP2040 GPIO");
}

#[test]
fn startup_button_label_is_in_applied_log() {
    let dir = scratch("button");
    let fw = firmware(dir.path(), false);
    let script = dir.join("applied.toml");
    let out = run(&[
        "run",
        "--verbose",
        fw.to_str().unwrap(),
        "--load-addr",
        "0x20000000",
        "--timeout",
        "3tick",
        "--component",
        "button,pin=GP0,name=SW,active=high",
        "--component",
        "led,pin=GP0,name=Light",
        "--component",
        "led,pin=GP0,name=Second",
        "--press-button",
        "0",
        "--record-input",
        script.to_str().unwrap(),
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let summary = String::from_utf8_lossy(&out.stderr);
    for line in ["[0] SW: pressed", "[1] Light: on", "[2] Second: on"] {
        assert!(summary.contains(line), "{summary}");
    }
    let replay = run(&[
        "run",
        "--verbose",
        fw.to_str().unwrap(),
        "--load-addr",
        "0x20000000",
        "--timeout",
        "3tick",
        "--component",
        "button,pin=GP0,name=SW,active=high",
        "--input",
        script.to_str().unwrap(),
    ]);
    assert!(
        replay.status.success() && String::from_utf8_lossy(&replay.stderr).contains("SW: pressed"),
        "{replay:?}"
    );
    let applied =
        mimop_record::input::InputScript::from_toml(&std::fs::read_to_string(script).unwrap())
            .unwrap();
    assert!(
        matches!(&applied.events[0].action, mimop_record::input::Action::Button { name, pressed: true } if name == "SW")
    );
}

#[test]
fn rp2350_boards_accept_exposed_adc_and_reject_unexposed_channels() {
    let Some(elf) = mimop_testkit::firmware::build_m33_asm(env!("CARGO_MANIFEST_DIR"), "blink_sio")
    else {
        mimop_testkit::toolchain::require_toolchain_or_skip("ARM toolchain unavailable");
        return;
    };
    let dir = scratch("rp2350-adc");
    let fw = dir.join("blink.elf");
    let script = dir.join("adc.toml");
    std::fs::write(&fw, elf).unwrap();
    for (board, highest, unavailable) in [("pico2", 3, 4), ("xiao-rp2350", 2, 3)] {
        for channel in [0, highest] {
            std::fs::write(
                &script,
                format!("version = 1\n[[event]]\ntick = 0\nadc = {channel}\nvolts = 1.0\n"),
            )
            .unwrap();
            let out = run(&[
                "run",
                fw.to_str().unwrap(),
                "--board",
                board,
                "--timeout",
                "1000tick",
                "--input",
                script.to_str().unwrap(),
            ]);
            assert!(
                out.status.success(),
                "{board} ADC{channel}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
        std::fs::write(
            &script,
            format!("version = 1\n[[event]]\ntick = 0\nadc = {unavailable}\nvolts = 1.0\n"),
        )
        .unwrap();
        let out = run(&[
            "run",
            fw.to_str().unwrap(),
            "--board",
            board,
            "--input",
            script.to_str().unwrap(),
        ]);
        assert_eq!(out.status.code(), Some(2), "{board}");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("source 2 event 1") && stderr.contains("unsupported"),
            "{stderr}"
        );
    }
}

#[test]
fn pico_uart_echo_has_decodable_rx_and_tx() {
    let Some(elf) = mimop_testkit::firmware::build_c(env!("CARGO_MANIFEST_DIR"), "uart_dual_echo")
    else {
        mimop_testkit::toolchain::require_toolchain_or_skip("ARM toolchain unavailable");
        return;
    };
    let dir = scratch("uart");
    let fw = dir.join("echo.elf");
    let script = dir.join("uart.toml");
    let vcd = dir.join("uart.vcd");
    std::fs::write(&fw, elf).unwrap();
    std::fs::write(
        &script,
        "version = 1\n[[event]]\ntick = 1000\nuart = 0\ntext = 'Q'\nbaud = 115200\n",
    )
    .unwrap();
    let out = run(&[
        "run",
        fw.to_str().unwrap(),
        "--timeout",
        "300000tick",
        "--input",
        script.to_str().unwrap(),
        "--vcd",
        vcd.to_str().unwrap(),
        "--vcd-signals",
        "uart0.*",
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        out.stdout.contains(&b'Q'),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    let capture = VcdCapture::parse(&std::fs::read_to_string(vcd).unwrap()).unwrap();
    let cfg = UartLineConfig {
        bit_ticks_num: 125_000_000,
        bit_ticks_den: 115_200,
        data_bits: 8,
        parity: UartParity::None,
        stop_bits: 1,
    };
    for kind in [SignalKind::UartRx(0), SignalKind::UartTx(0)] {
        let var = capture
            .vars
            .iter()
            .position(|v| v.canonical_signal() == Some(kind))
            .unwrap();
        let edges = capture
            .changes
            .iter()
            .filter(|c| c.var == var)
            .filter_map(|c| {
                match c.value {
                    Value::V0 => Some(false),
                    Value::V1 => Some(true),
                    _ => None,
                }
                .map(|v| {
                    (
                        (u128::from(c.time) * capture.timescale_fs * 125_000_000
                            / 1_000_000_000_000_000) as u64,
                        v,
                    )
                })
            })
            .collect::<Vec<_>>();
        let decoded = UartLineDecoder::decode(&edges, true, cfg);
        assert!(
            decoded.iter().any(|d| d.byte == b'Q' && !d.framing_error),
            "{kind:?}: {decoded:?}"
        );
    }
}

#[test]
fn mapped_uart_stimulus_matches_input_script() {
    let Some(elf) = mimop_testkit::firmware::build_c(env!("CARGO_MANIFEST_DIR"), "uart_dual_echo")
    else {
        mimop_testkit::toolchain::require_toolchain_or_skip("ARM toolchain unavailable");
        return;
    };
    let dir = scratch("uart_stimulus");
    let fw = dir.join("echo.elf");
    let script = dir.join("uart.toml");
    let direct = dir.join("direct.vcd");
    let mapped = dir.join("mapped.vcd");
    std::fs::write(&fw, elf).unwrap();
    std::fs::write(
        &script,
        "version = 1\n[[event]]\ntick = 1000\nuart = 0\ntext = 'Q'\nbaud = 115200\n",
    )
    .unwrap();
    let base = ["--timeout", "100000tick", "--vcd-signals", "uart0.*"];
    let mut args = vec!["run", fw.to_str().unwrap()];
    args.extend(base);
    args.extend([
        "--input",
        script.to_str().unwrap(),
        "--vcd",
        direct.to_str().unwrap(),
    ]);
    let input = run(&args);
    assert!(
        input.status.success(),
        "{}",
        String::from_utf8_lossy(&input.stderr)
    );
    let stimulus = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/uart_q.vcd");
    let mut args = vec!["run", fw.to_str().unwrap()];
    args.extend(base);
    args.extend([
        "--stimulus",
        stimulus.to_str().unwrap(),
        "--stimulus-map",
        "uart0_rx=uart0@115200",
        "--vcd",
        mapped.to_str().unwrap(),
    ]);
    let driven = run(&args);
    assert!(
        driven.status.success(),
        "{}",
        String::from_utf8_lossy(&driven.stderr)
    );
    assert!(String::from_utf8_lossy(&driven.stderr).contains("uart0@115200"));
    assert_eq!(input.stdout, driven.stdout);
    assert_eq!(
        std::fs::read(direct).unwrap(),
        std::fs::read(mapped).unwrap()
    );
}

#[test]
fn recorded_gpio_vcd_replays_on_pico_and_pico2() {
    for (board, hz) in [("pico", 125_000_000), ("pico2", 150_000_000)] {
        let dir = scratch(&format!("gpio_vcd_replay_{board}"));
        let fw = if board == "pico2" {
            let Some(elf) =
                mimop_testkit::firmware::build_m33_asm(env!("CARGO_MANIFEST_DIR"), "blink_sio")
            else {
                mimop_testkit::toolchain::require_toolchain_or_skip("M33 toolchain unavailable");
                continue;
            };
            let path = dir.join("blink.elf");
            std::fs::write(&path, elf).unwrap();
            path
        } else {
            firmware(dir.path(), false)
        };
        let script = dir.join("events.toml");
        let first = dir.join("first.vcd");
        let second = dir.join("second.vcd");
        std::fs::write(&script, "version = 1\n[[event]]\ntick = 0\ngpio = 0\nlevel = 'high'\n[[event]]\ntick = 100\ngpio = 0\nlevel = 'low'\n[[event]]\ntick = 2002\ngpio = 0\nlevel = 'release'\n").unwrap();
        let common = [
            "--board",
            board,
            "--timeout",
            "2100tick",
            "--vcd-signals",
            "gpio0,gpio0.in",
        ];
        let mut args = vec!["run", fw.to_str().unwrap()];
        args.extend(common);
        args.extend([
            "--input",
            script.to_str().unwrap(),
            "--vcd",
            first.to_str().unwrap(),
        ]);
        if board == "pico" {
            args.extend(["--load-addr", "0x20000000"]);
        }
        let original = run(&args);
        assert!(
            original.status.success(),
            "{}",
            String::from_utf8_lossy(&original.stderr)
        );
        let mut args = vec!["run", fw.to_str().unwrap()];
        args.extend(common);
        args.extend([
            "--stimulus",
            first.to_str().unwrap(),
            "--vcd",
            second.to_str().unwrap(),
        ]);
        if board == "pico" {
            args.extend(["--load-addr", "0x20000000"]);
        }
        let replay = run(&args);
        assert!(
            replay.status.success(),
            "{}",
            String::from_utf8_lossy(&replay.stderr)
        );
        assert_eq!(original.stdout, replay.stdout, "{board}");
        assert_eq!(
            std::fs::read(&first).unwrap(),
            std::fs::read(&second).unwrap(),
            "{board}"
        );
        if hz == 150_000_000 {
            assert!(String::from_utf8_lossy(&original.stderr).contains("quantised"));
        }
    }
}

#[test]
fn recorded_multibyte_uart_vcd_replays_exact_edges() {
    let Some(elf) = mimop_testkit::firmware::build_c(env!("CARGO_MANIFEST_DIR"), "uart_dual_echo")
    else {
        mimop_testkit::toolchain::require_toolchain_or_skip("ARM toolchain unavailable");
        return;
    };
    let dir = scratch("uart_multibyte_roundtrip");
    let fw = dir.join("echo.elf");
    std::fs::write(&fw, elf).unwrap();
    let script = dir.join("events.toml");
    let first = dir.join("first.vcd");
    let second = dir.join("second.vcd");
    std::fs::write(&script, "version = 1\n[[event]]\ntick = 1000\nuart = 0\ntext = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz'\nbaud = 115200\n").unwrap();
    let common = ["--timeout", "700000tick", "--vcd-signals", "uart0.*"];
    let mut args = vec!["run", fw.to_str().unwrap()];
    args.extend(common);
    args.extend([
        "--input",
        script.to_str().unwrap(),
        "--vcd",
        first.to_str().unwrap(),
    ]);
    let original = run(&args);
    assert!(
        original.status.success(),
        "{}",
        String::from_utf8_lossy(&original.stderr)
    );
    let mut args = vec!["run", fw.to_str().unwrap()];
    args.extend(common);
    args.extend([
        "--stimulus",
        first.to_str().unwrap(),
        "--stimulus-map",
        "uart0_rx=uart0@115200",
        "--vcd",
        second.to_str().unwrap(),
    ]);
    let replay = run(&args);
    assert!(
        replay.status.success(),
        "{}",
        String::from_utf8_lossy(&replay.stderr)
    );
    assert_eq!(original.stdout, replay.stdout);
    assert_eq!(
        std::fs::read(&first).unwrap(),
        std::fs::read(&second).unwrap()
    );
}

#[test]
fn scheduled_inputs_match_fast_step_and_recording_paths_on_each_soc() {
    let configs = [
        ("pico", build_fixture("input_observer")),
        (
            "pico2",
            mimop_testkit::firmware::build_m33_asm(env!("CARGO_MANIFEST_DIR"), "blink_sio").map(
                |bytes| {
                    let dir = scratch("fast_pico2");
                    let path = dir.join("fw.elf");
                    std::fs::write(&path, bytes).unwrap();
                    (dir, path)
                },
            ),
        ),
        (
            "arduino-uno",
            mimop_testkit::firmware::build_avr_asm(
                env!("CARGO_MANIFEST_DIR"),
                "int0_eeprom_counter",
            )
            .map(|bytes| {
                let dir = scratch("fast_uno");
                let path = dir.join("fw.elf");
                std::fs::write(&path, bytes).unwrap();
                (dir, path)
            }),
        ),
    ];
    for (board, fw) in configs {
        let Some((_fw_dir, fw)) = fw else {
            mimop_testkit::toolchain::require_toolchain_or_skip(&format!(
                "{board}: toolchain unavailable"
            ));
            continue;
        };
        let dir = scratch(&format!("fast_schedule_{board}"));
        let script = dir.join("events.toml");
        let pin = if board == "arduino-uno" { 17 } else { 0 };
        std::fs::write(&script, format!("version = 1\n[[event]]\ntick = 0\ngpio = {pin}\nlevel = 'high'\n[[event]]\ntick = 100\ngpio = {pin}\nlevel = 'low'\n[[event]]\ntick = 100\ngpio = {pin}\nlevel = 'high'\n[[event]]\ntick = 2002\ngpio = {pin}\nlevel = 'low'\n")).unwrap();
        let mut logs = Vec::new();
        let mut outputs = Vec::new();
        for mode in ["fast", "step", "vcd"] {
            let log = dir.join(format!("{mode}.toml"));
            let vcd = dir.join(format!("{mode}.vcd"));
            let mut args = vec![
                "run",
                fw.to_str().unwrap(),
                "--board",
                board,
                "--input",
                script.to_str().unwrap(),
                "--record-input",
                log.to_str().unwrap(),
            ];
            if mode == "step" {
                args.extend(["--steps", "3000"]);
            } else {
                args.extend(["--timeout", "2200tick"]);
            }
            if mode == "vcd" {
                args.extend([
                    "--vcd",
                    vcd.to_str().unwrap(),
                    "--vcd-signals",
                    if board == "arduino-uno" {
                        "gpio17.in"
                    } else {
                        "gpio0.in"
                    },
                ]);
            }
            let output = run(&args);
            assert!(
                output.status.success(),
                "{board}/{mode}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            logs.push(std::fs::read_to_string(log).unwrap());
            outputs.push(output.stdout);
        }
        assert_eq!(logs[0], logs[1], "{board} fast vs step applied ticks");
        assert_eq!(logs[0], logs[2], "{board} fast vs VCD applied ticks");
        assert_eq!(outputs[0], outputs[1], "{board} output");
        assert_eq!(outputs[0], outputs[2], "{board} output");
    }
}

#[test]
fn steps_without_vcd_applies_tick_zero_before_first_step() {
    let Some((_fw_dir, fw)) = build_fixture("input_observer") else {
        return;
    };
    let dir = scratch("steps_tick_zero");
    let script = dir.join("event.toml");
    let applied = dir.join("applied.toml");
    std::fs::write(
        &script,
        "version = 1\n[[event]]\ntick = 0\ngpio = 0\nlevel = 'high'\n",
    )
    .unwrap();
    let result = run(&[
        "run",
        fw.to_str().unwrap(),
        "--steps",
        "1",
        "--input",
        script.to_str().unwrap(),
        "--record-input",
        applied.to_str().unwrap(),
    ]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let recorded =
        mimop_record::input::InputScript::from_toml(&std::fs::read_to_string(applied).unwrap())
            .unwrap();
    assert_eq!(recorded.events[0].at, mimop_record::input::At::Tick(0));
}

#[test]
fn session_split_limits_match_step_mode_with_real_firmware() {
    use mimop_core::board::{BoardControl, BoardSystem};
    use mimop_core::board_io::{BoardInput, BoardSignals};
    use mimop_record::input::{Action, At, InputEvent, Level, PinRef};
    use mimop_record::replay::InputSchedule;
    use mimop_record::session::{Session, SessionOptions};

    fn check<B: BoardSystem + BoardControl + BoardInput + BoardSignals>(
        make: impl Fn() -> B,
        elf: &[u8],
        pin: u8,
    ) {
        let run = |step_mode, limits: &[u64]| {
            let mut board = make();
            board
                .load_elf(elf)
                .unwrap_or_else(|e| panic!("{}: {e}", board.board_name()));
            let hz = board.sys_clk_hz();
            let events = [
                (0, Level::High),
                (100, Level::Low),
                (100, Level::High),
                (201, Level::Low),
                (333, Level::Release),
            ]
            .map(|(tick, level)| InputEvent {
                at: At::Tick(tick),
                action: Action::Gpio {
                    pin: PinRef::Number(pin),
                    level,
                },
            });
            let mut session = Session::new(SessionOptions { step_mode });
            session.set_schedule(InputSchedule::new(vec![events.to_vec()], hz, &|_| None).unwrap());
            for limit in limits {
                session.run_until(&mut board, *limit).unwrap();
            }
            let report = session.finish(&mut board).unwrap();
            (
                report
                    .applied
                    .entries
                    .iter()
                    .map(|entry| (entry.applied_tick, entry.action.clone()))
                    .collect::<Vec<_>>(),
                board.gpio_output_state(),
                board.gpio_pad_levels(),
                report.uart_tx,
            )
        };
        let fast = run(false, &[57, 125, 256, 500]);
        let step = run(true, &[57, 125, 256, 500]);
        assert_eq!(fast, step);
        assert_eq!(fast.0.len(), 5);
        assert_eq!(fast.0[1].0, fast.0[2].0);
    }

    if let Some((_fw_dir, fw)) = build_fixture("input_observer") {
        check(mimop_pico::PicoSystem::new, &std::fs::read(fw).unwrap(), 0);
    }
    if let Some(fw) =
        mimop_testkit::firmware::build_m33_asm(env!("CARGO_MANIFEST_DIR"), "blink_sio")
    {
        check(mimop_pico2::Pico2System::new, &fw, 0);
    }
    if let Some(fw) =
        mimop_testkit::firmware::build_avr_asm(env!("CARGO_MANIFEST_DIR"), "int0_eeprom_counter")
    {
        check(mimop_arduino_uno::ArduinoUnoSystem::new, &fw, 17);
    }
}
