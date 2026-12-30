use std::process::Command;
#[test]
fn runs_nucleo_hal_serial() {
    let Some(fw) = mimop_testkit::firmware::build_f411_hal(env!("CARGO_MANIFEST_DIR")) else {
        return;
    };
    let scratch = mimop_testkit::scratch::ScratchDir::new("cli-nucleo-hal-serial");
    let path = scratch.join("serial.elf");
    std::fs::write(&path, fw.serial).unwrap();
    let run = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .args([
            "run",
            path.to_str().unwrap(),
            "--board",
            "nucleo-f411re",
            "--timeout",
            "250000tick",
        ])
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert!(String::from_utf8_lossy(&run.stdout).contains("value: 00"));
}
#[test]
fn runs_nucleo_embassy_blinky_with_rtt() {
    let Some(fw) = mimop_testkit::firmware::build_f411_embassy(env!("CARGO_MANIFEST_DIR")) else {
        return;
    };
    let scratch = mimop_testkit::scratch::ScratchDir::new("cli-nucleo-embassy-rtt");
    let path = scratch.join("blinky.elf");
    std::fs::write(&path, fw.blinky).unwrap();
    let run = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .args([
            "run",
            path.to_str().unwrap(),
            "--board",
            "nucleo-f411re",
            "--rtt",
            "--timeout",
            "5000000tick",
        ])
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(stderr.contains("Hello World!"), "{stderr}");
    assert!(stderr.contains("high"), "{stderr}");
    assert!(stderr.contains("low"), "{stderr}");
}
#[test]
fn runs_nucleo_freertos_first_tasks() {
    let Some(elf) = mimop_testkit::firmware::build_f411_freertos(env!("CARGO_MANIFEST_DIR")) else {
        return;
    };
    let scratch = mimop_testkit::scratch::ScratchDir::new("cli-nucleo-freertos");
    let path = scratch.join("freertos.elf");
    std::fs::write(&path, elf).unwrap();
    let run = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .args([
            "run",
            path.to_str().unwrap(),
            "--board",
            "nucleo-f411re",
            "--timeout",
            "120000tick",
        ])
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let stdout = String::from_utf8_lossy(&run.stdout);
    assert!(stdout.starts_with("A 1\nQ 1\nB 1\n"), "{stdout}");
}
#[test]
fn runs_nucleo_firmware_and_checks_registers() {
    let Some(elf) = mimop_testkit::firmware::build_m4_asm(env!("CARGO_MANIFEST_DIR"), "hello")
    else {
        return;
    };
    let scratch = mimop_testkit::scratch::ScratchDir::new("cli-nucleo");
    let path = scratch.join("hello.elf");
    std::fs::write(&path, elf).unwrap();
    let run = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .args([
            "run",
            path.to_str().unwrap(),
            "--board",
            "nucleo-f411re",
            "--timeout",
            "60000tick",
        ])
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(run.stdout, b"Hello, Nucleo!\r\n");
    let check = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .args([
            "check",
            path.to_str().unwrap(),
            "--board",
            "nucleo-f411re",
            "--timeout",
            "220000tick",
            "--assert",
            "r8 >= 10",
            "--assert",
            "!halted",
        ])
        .output()
        .unwrap();
    assert!(
        check.status.success(),
        "{}",
        String::from_utf8_lossy(&check.stderr)
    );
    let too_short = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .args([
            "check",
            path.to_str().unwrap(),
            "--board",
            "nucleo-f411re",
            "--timeout",
            "1000tick",
            "--assert",
            "r8 >= 10",
        ])
        .output()
        .unwrap();
    assert!(!too_short.status.success());
    let trace = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .args([
            "run",
            path.to_str().unwrap(),
            "--board",
            "nucleo-f411re",
            "--trace",
            "--steps",
            "5",
        ])
        .output()
        .unwrap();
    assert!(
        trace.status.success(),
        "{}",
        String::from_utf8_lossy(&trace.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&trace.stderr)
            .lines()
            .filter(|line| line.contains("PC=0x"))
            .count(),
        5
    );
    let regs = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .args([
            "run",
            path.to_str().unwrap(),
            "--board",
            "nucleo-f411re",
            "--trace-regs",
            "--steps",
            "1",
        ])
        .output()
        .unwrap();
    assert!(regs.status.success());
    assert!(String::from_utf8_lossy(&regs.stderr).contains("r0="));
}

#[test]
fn bus_component_options() {
    let run = |args: &[&str], ok: bool, expected: &str| {
        let result = Command::new(env!("CARGO_BIN_EXE_mimop"))
            .args(args)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert_eq!(result.status.success(), ok, "{stderr}");
        assert!(stderr.contains(expected), "{stderr}");
    };
    let spec = "24c02,scl=PB8,sda=PB9";
    run(
        &["run", "x", "--component", "unknown"],
        false,
        "unknown component model",
    );
    run(
        &["check", "--load-state", "x", "--component", spec],
        false,
        "cannot be used with",
    );
    let Some(elf) = mimop_testkit::firmware::build_m4_asm(env!("CARGO_MANIFEST_DIR"), "hello")
    else {
        return;
    };
    let scratch = mimop_testkit::scratch::ScratchDir::new("cli-component");
    let path = scratch.join("hello.elf");
    std::fs::write(&path, elf).unwrap();
    let path = path.to_str().unwrap();
    for (control, ok, reason) in [
        ("button,pin=PA0,name=A", true, ""),
        ("button,pin=PC13,name=A", false, "board button"),
        ("button,pin=PB8,name=A", false, "already used"),
    ] {
        run(
            &[
                "run",
                path,
                "--board",
                "nucleo-f411re",
                "--steps",
                "2",
                "--component",
                spec,
                "--component",
                control,
            ],
            ok,
            reason,
        );
    }
    run(
        &["run", path, "--board", "pico", "--component", spec],
        false,
        "does not support --component",
    );
    run(
        &[
            "run",
            path,
            "--board",
            "nucleo-f411re",
            "--component",
            "24c02,scl=PB8,sda=PA0",
        ],
        false,
        "no matching I2C",
    );
    run(
        &[
            "run",
            path,
            "--board",
            "nucleo-f411re",
            "--steps",
            "2",
            "--verbose",
            "--component",
            spec,
            "--component",
            "spi-echo,sck=PA5,mosi=PA7",
        ],
        true,
        "never routed (SPI1): SCK PA5 (SPI1_SCK): MODER=input, needs AF5",
    );
}

#[test]
fn eeprom_uart() {
    let Some(elf) =
        mimop_testkit::firmware::build_m4_asm(env!("CARGO_MANIFEST_DIR"), "eeprom_uart")
    else {
        return;
    };
    let release =
        mimop_testkit::firmware::build_m4_asm(env!("CARGO_MANIFEST_DIR"), "eeprom_release")
            .unwrap();
    let tmp = mimop_testkit::scratch::ScratchDir::new("cli-eeprom");
    std::fs::write(tmp.join("fw.elf"), elf).unwrap();
    std::fs::write(tmp.join("release.elf"), release).unwrap();
    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_mimop"))
            .current_dir(tmp.join("."))
            .args(args)
            .args(["--board", "nucleo-f411re"])
            .output()
            .unwrap();
        let err = String::from_utf8(out.stderr).unwrap();
        assert!(out.status.success(), "{err}");
        (String::from_utf8(out.stdout).unwrap(), err)
    };
    let spec = "24c02,scl=PB8,sda=PB9";
    let (uart, err) = run(&[
        "run",
        "release.elf",
        "--component",
        spec,
        "--steps",
        "50000",
        "--save-state",
        "released",
    ]);
    assert!(uart.contains("*\n"), "{uart} {err}");
    assert!(
        err.contains(
            "component 0: I2C1 24c02@0x50,scl=PB8,sda=PB9: routed, released by end of run"
        ) && !err.contains("warning: --component"),
        "{err}"
    );
    let (_, err) = run(&["run", "--load-state", "released", "--steps", "10"]);
    assert!(
        err.contains(": routed, released by end of run") && !err.contains("warning: --component"),
        "{err}"
    );
    let (uart, err) = run(&[
        "run",
        "fw.elf",
        "--component",
        "24c02,scl=PB6,sda=PB7",
        "--steps",
        "50000",
    ]);
    assert!(uart.contains("!\n"), "{uart}");
    assert!(
        err.contains("never routed (I2C1)") && err.contains("SCL PB6") && err.contains("SDA PB7"),
        "{err}"
    );
    let (_, err) = run(&[
        "run",
        "fw.elf",
        "--component",
        spec,
        "--steps",
        "10000",
        "--component",
        "spi-echo,sck=PA5,mosi=PA7",
        "--save-state",
        "state",
    ]);
    assert!(
        err.lines()
            .any(|line| line == "component 0: I2C1 24c02@0x50,scl=PB8,sda=PB9: routed"),
        "{err}"
    );
    let (uart, err) = run(&["run", "--load-state", "state", "--steps", "50000"]);
    assert!(uart.contains("*\n"), "{uart} {err}");
    assert_eq!(err.matches("warning: --component").count(), 1, "{err}");
    assert!(err.contains("never routed (SPI1)"), "{err}");
    std::fs::write(
        tmp.join("check.toml"),
        format!("firmware='fw.elf'\ncomponent=['{spec}']\n"),
    )
    .unwrap();
    let (_, err) = run(&[
        "check",
        "fw.elf",
        "--fixture",
        "check.toml",
        "--verbose",
        "--steps",
        "50000",
        "--expect-uart",
        "*\n",
        "--component",
        "spi-echo,sck=PA5,mosi=PA7",
    ]);
    assert!(err.contains("never routed (SPI1)"), "{err}");
    assert!(
        err.contains("SCK PA5 (SPI1_SCK)") && err.contains("component 1: I2C1"),
        "{err}"
    );
    #[cfg(feature = "scenario")]
    {
        std::fs::write(
            tmp.join("test.ts"),
            r#"import type { Scenario } from "mimop-scenario";
 export default async function(s: Scenario<"nucleo-f411re">) {
 await s.wait(s.uart(0).line("*"), {within:"100ms"});
 }"#,
        )
        .unwrap();
        run(&[
            "run",
            "fw.elf",
            "--component",
            spec,
            "--scenario",
            "test.ts",
        ]);
        std::fs::write(
            tmp.join("test.ts"),
            r#"import type { ComponentSpec, Scenario } from "mimop-scenario";
export const components: ComponentSpec[] = ["24c02,scl=PB8,sda=PB9"];
export default async function (s: Scenario<"nucleo-f411re">) {
  await s.wait(s.uart(0).line("*"), { within: "100ms" });
}"#,
        )
        .unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mimop"))
            .current_dir(tmp.join("."))
            .args(["run", "--load-state", "released", "--scenario", "test.ts"])
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(
            !out.status.success()
                && err.contains("--load-state/--save-state cannot be combined with --scenario"),
            "{err}"
        );
        let (_, err) = run(&["run", "fw.elf", "--scenario", "test.ts"]);
        assert!(
            err.contains("component 0: I2C1 24c02@0x50,scl=PB8,sda=PB9: routed"),
            "{err}"
        );
        std::fs::write(
            tmp.join("check.toml"),
            "firmware='fw.elf'\ncomponent=['24c02@0x51,scl=PB8,sda=PB9']\n",
        )
        .unwrap();
        let (_, err) = run(&[
            "check",
            "fw.elf",
            "--component",
            "spi-echo,sck=PA5,mosi=PA7",
            "--fixture",
            "check.toml",
            "--scenario",
            "test.ts",
            "--expect-uart",
            "*\n",
        ]);
        assert!(
            err.contains("component 1: I2C1 24c02@0x51")
                && err.contains("component 2: I2C1 24c02@0x50"),
            "{err}"
        );
    }
}

#[test]
fn component_help_covers_controls_and_buses() {
    for command in ["run", "check"] {
        let output = Command::new(env!("CARGO_BIN_EXE_mimop"))
            .args([command, "--help"])
            .output()
            .unwrap();
        assert!(output.status.success());
        let text = String::from_utf8(output.stdout).unwrap();
        let option = text
            .split_once("--component <SPEC>")
            .unwrap()
            .1
            .split("\n\n")
            .next()
            .unwrap();
        for term in ["button", "joystick", "SPI", "I2C"] {
            assert!(option.contains(term), "{option}");
        }
    }
}
