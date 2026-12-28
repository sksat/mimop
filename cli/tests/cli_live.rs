use essiun_testkit::scratch::ScratchDir;
use std::process::Command;
use std::time::{Duration, Instant};

#[path = "support/arm.rs"]
mod arm;

#[test]
fn speed_preserves_execution() {
    let dir = ScratchDir::new("live");
    let idle = dir.join("idle.bin");
    let sleep = dir.join("sleep.elf");
    std::fs::write(&idle, [0xfe, 0xe7]).unwrap();
    // STM32 can skip sleeping ticks even in debug builds.
    std::fs::write(
        &sleep,
        arm::arm_elf_image(0x0800_0000, 0x2002_0000, &[0xbf30, 0xe7fe], &[]),
    )
    .unwrap();
    let pico = ["--load-addr", "0x20000000"];
    let input = dir.join("input.toml");
    let recorded = dir.join("recorded.json");
    std::fs::write(
        &input,
        "version = 1\n[[event]]\ntick = 5\ngpio = 0\nlevel = 'high'\n",
    )
    .unwrap();
    for (firmware, board, args, factor, ticks) in [
        (
            &sleep,
            ["--board", "nucleo-f411re"],
            &[][..],
            "1",
            "4800000",
        ),
        (&idle, pico, &["--steps", "3750"][..], "0.0001", "3750"),
        (
            &idle,
            pico,
            &["--vcd", "wave.vcd", "--vcd-signals", "gpio0.in"][..],
            "0.0001",
            "3750",
        ),
    ] {
        let run = |speed| {
            let start = Instant::now();
            let output = Command::new(env!("CARGO_BIN_EXE_essiun"))
                .current_dir(dir.path())
                .arg("run")
                .arg(firmware)
                .args(board)
                .args(["--verbose", "--timeout", ticks, "--speed", speed])
                .args(args)
                .arg("--input")
                .arg(&input)
                .arg("--record-input")
                .arg(&recorded)
                .output()
                .unwrap();
            let elapsed = start.elapsed();
            let stderr = String::from_utf8(output.stderr).unwrap();
            assert!(output.status.success(), "{stderr}");
            assert!(stderr.contains(&format!("Tick: {ticks}")), "{stderr}");
            let state = stderr
                .split_once("--- Final State ---")
                .unwrap()
                .1
                .to_owned();
            (
                elapsed,
                (state, output.stdout, std::fs::read(&recorded).unwrap()),
            )
        };
        let (fast, expected) = run("max");
        let (paced, actual) = run(factor);
        assert_eq!(actual, expected);
        assert!(paced >= Duration::from_millis(300), "{paced:?}");
        assert!(
            fast + Duration::from_millis(100) < paced,
            "{fast:?} vs {paced:?}"
        );
    }
}

#[test]
fn rejects_invalid_speed() {
    for speed in ["0", "-1", "NaN", "inf", "fast"] {
        let output = Command::new(env!("CARGO_BIN_EXE_essiun"))
            .args(["run", "idle.bin", &format!("--speed={speed}")])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&output.stderr).contains("--speed"));
    }
}

#[test]
fn rejects_other_run_loops() {
    for command in ["run", "check"] {
        for option in [
            "--gdb=1234",
            "--bmp=1234",
            "--semihosting",
            #[cfg(feature = "scenario")]
            "--scenario=test.ts",
        ] {
            let output = Command::new(env!("CARGO_BIN_EXE_essiun"))
                .args([command, "idle.bin", "--speed", "1", option])
                .output()
                .unwrap();
            let error = String::from_utf8_lossy(&output.stderr);
            assert!(!output.status.success());
            assert!(
                error.contains("--speed") && error.contains(option.split('=').next().unwrap()),
                "{error}"
            );
        }
    }
}
