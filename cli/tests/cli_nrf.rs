use mimop_testkit::{firmware::build_nrf, scratch::ScratchDir};
use std::process::Command;
#[test]
fn run_and_check() {
    let dir = ScratchDir::new("nrf-cli");
    let path = dir.join("blink.elf");
    for (board, bin, led) in [
        ("nrf52840-dk", "dk-blinky", "LED1"),
        ("xiao-nrf52840", "xiao-blinky", "RED"),
    ] {
        let Some(elf) = build_nrf(env!("CARGO_MANIFEST_DIR"), "firmware-embassy", bin) else {
            return;
        };
        std::fs::write(&path, elf).unwrap();
        for command in ["run", "check"] {
            let output = Command::new(env!("CARGO_BIN_EXE_mimop"))
                .arg(command)
                .arg(&path)
                .args([
                    "--board",
                    board,
                    "--rtt",
                    "--verbose",
                    "--timeout",
                    "1510ms",
                ])
                .output()
                .unwrap();
            let log = String::from_utf8_lossy(&output.stderr);
            let edges: Vec<u64> = log
                .lines()
                .filter(|l| l.starts_with("tick ") && l.contains(led))
                .filter_map(|l| l.split_whitespace().nth(1)?.parse().ok())
                .filter(|&t| t > 1_000_000)
                .collect();
            assert_eq!(edges.len(), 3, "{log}");
            assert!(edges.windows(2).all(|w| w[1] - w[0] == 32_000_000), "{log}");
            assert!(
                output.status.success()
                    && log.contains("led off!")
                    && log.contains(&format!("{led} on")),
                "{log}"
            );
        }
    }
}

#[test]
fn dongle_runs_a_local_arm_firmware() {
    let Some(elf) = mimop_testkit::firmware::build_m4_asm_with_script(
        concat!(env!("CARGO_MANIFEST_DIR"), "/../board/nrf52840-dongle"),
        "dongle-blink",
        "nrf52840.ld",
    ) else {
        return;
    };
    let dir = ScratchDir::new("nrf-dongle-cli");
    let path = dir.join("blink.elf");
    std::fs::write(&path, elf).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .arg("run")
        .arg(path)
        .args(["--board", "nrf52840-dongle", "--timeout", "32tick"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
}

#[test]
fn button_vcd() {
    let Some(elf) = build_nrf(env!("CARGO_MANIFEST_DIR"), "firmware-embassy", "button") else {
        return;
    };
    let dir = ScratchDir::new("nrf-vcd");
    let path = dir.join("button.elf");
    let input = dir.join("button.toml");
    let vcd = dir.join("button.vcd");
    std::fs::write(&path, elf).unwrap();
    std::fs::write(&input,"version = 1\n[[event]]\ntick = 74000\nbutton = 'B1'\n[[event]]\ntick = 77000\ngpio = 47\nlevel = 'high'\n").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .arg("check")
        .arg(path)
        .args([
            "--board",
            "nrf52840-dk",
            "--verbose",
            "--timeout",
            "79000tick",
            "--input",
        ])
        .arg(input)
        .args(["--vcd-signals", "gpio13,gpio47.in", "--vcd"])
        .arg(&vcd)
        .output()
        .unwrap();
    let log = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success() && log.contains("LED1 on"), "{log}");
    let text = std::fs::read_to_string(vcd).unwrap();
    assert!(
        text.contains("gpio47") && text.contains("P0_13") && text.contains("nrf52840_dk"),
        "{text}"
    );
    // At 64 MHz tick 77000 falls exactly at 1203125000 ps.
    assert!(text.contains("#1203125000\n1\""), "{text}");
}

#[test]
fn uart_console() {
    let Some(elf) = build_nrf(env!("CARGO_MANIFEST_DIR"), "firmware-hal", "uart-hello") else {
        return;
    };
    let dir = ScratchDir::new("nrf-uart");
    let path = dir.join("hello.elf");
    std::fs::write(&path, elf).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .arg("run")
        .arg(path)
        .args(["--board", "nrf52840-dk", "--timeout", "5ms"])
        .output()
        .unwrap();
    assert!(
        out.status.success() && String::from_utf8_lossy(&out.stdout).contains("Hello, World!"),
        "{out:?}"
    );
}

#[test]
fn scenario_echo() {
    let Some(elf) = build_nrf(env!("CARGO_MANIFEST_DIR"), "firmware-embassy", "echo") else {
        return;
    };
    let dir = ScratchDir::new("nrf-echo");
    let path = dir.join("echo.elf");
    let script = dir.join("echo.ts");
    std::fs::write(&path, elf).unwrap();
    std::fs::write(
        &script,
        r#"export default async function (s) {
await s.sleep("2ms");
s.uart(1).send("ok\n", { baud: 115200 });
await s.wait(s.uart(1).line("ok"), {within: "5ms"});
}"#,
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .arg("run")
        .arg(path)
        .args(["--board", "xiao-nrf52840", "--scenario"])
        .arg(script)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
}

#[test]
fn analog_input_and_scenario_drive_the_same_pwm_edges() {
    let Some(elf) = build_nrf(env!("CARGO_MANIFEST_DIR"), "firmware-embassy", "analog") else {
        return;
    };
    let dir = ScratchDir::new("nrf-analog");
    let path = dir.join("analog.elf");
    std::fs::write(&path, elf).unwrap();
    let mut traces = vec![];
    for (option, file, script) in [
        (
            "--input",
            "inputs.toml",
            "version = 1\n[[event]]\ntick = 64000\nadc = 0\nvolts = 1.8\n",
        ),
        (
            "--scenario",
            "inputs.ts",
            r#"export default async function(s) {
await s.sleep("1ms");
s.adc(0).setMillivolts(1800);
await s.sleep("13ms");
}"#,
        ),
    ] {
        let input = dir.join(file);
        std::fs::write(&input, script).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mimop"))
            .arg("check")
            .arg(&path)
            .args([
                "--board",
                "nrf52840-dk",
                "--timeout",
                "14ms",
                "--verbose",
                option,
            ])
            .arg(input)
            .output()
            .unwrap();
        let log = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{log}");
        let edges: Vec<u64> = log
            .lines()
            .filter(|l| l.starts_with("tick ") && l.contains("LED1"))
            .filter_map(|l| l.split_whitespace().nth(1)?.parse().ok())
            .filter(|&t| t > 784000)
            .collect();
        assert!(
            edges.len() >= 8 && edges.windows(2).all(|w| w[1] - w[0] == 8192),
            "{log}"
        );
        traces.push(edges);
    }
    assert_eq!(traces[0], traces[1]);
}

// PS v1.1 §6.28.1.6.
#[test]
fn temperature_input() {
    let Some(elf) = build_nrf(env!("CARGO_MANIFEST_DIR"), "firmware-embassy", "dk-blinky") else {
        return;
    };
    let dir = ScratchDir::new("nrf-temperature");
    let path = dir.join("blink.elf");
    let record = dir.join("record.toml");
    let ts = dir.join("temperature.ts");
    std::fs::write(&path, elf).unwrap();
    std::fs::write(
        &ts,
        "export default async function(s) { s.setTemperature(-2.25); await s.sleep('1ms'); }",
    )
    .unwrap();
    for (flag, value) in [
        ("--temperature", "-2.25"),
        ("--scenario", ts.to_str().unwrap()),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mimop"))
            .arg("run")
            .arg(&path)
            .args([
                "--board",
                "nrf52840-dk",
                "--timeout",
                "2ms",
                flag,
                value,
                "--record-input",
            ])
            .arg(&record)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        assert!(
            std::fs::read_to_string(&record)
                .unwrap()
                .contains("temperature = -2.25")
        );
    }
}
