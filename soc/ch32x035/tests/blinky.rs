use mimop_ch32x035::*;
fn firmware(name: &str) -> Option<System> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    if !root.join("third_party/ch32-hal/Cargo.toml").exists() {
        mimop_testkit::toolchain::require_toolchain_or_skip("missing ch32-hal");
        return None;
    }
    static BUILD: std::sync::Once = std::sync::Once::new();
    BUILD.call_once(|| {
        let out = std::process::Command::new("sh")
            .arg("tests/firmware/check.sh")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    });
    let elf = std::fs::read(
        root.join("target/riscv32imc-unknown-none-elf/debug")
            .join(name),
    )
    .unwrap();
    Some(System::load(&elf).unwrap())
}

#[test]
fn blinky() {
    let Some(mut s) = firmware("blinky") else {
        return;
    };
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let elf = std::fs::read(root.join("target/riscv32imc-unknown-none-elf/debug/blinky")).unwrap();
    let mut bad = elf.clone();
    bad[24] = 1;
    assert!(System::load(&bad).is_err());
    bad = elf.clone();
    bad[18] = 40;
    assert!(System::load(&bad).is_err());

    let fixture: toml::Table = include_str!("firmware/expected.toml").parse().unwrap();
    let expected = &fixture["blinky"];
    let mut stepped = s.clone();
    for _ in 0..250000 {
        stepped.step_one().unwrap();
    }
    s.run_until(stepped.now).unwrap();
    assert_eq!(s, stepped);
    let checkpoint = s.save();
    s.run_until(3_000_000).unwrap();
    let mut replay = System::restore(checkpoint);
    for end in (1_500_000..3_000_000).step_by(777) {
        replay.run_until(end).unwrap();
    }
    replay.run_until(3_000_000).unwrap();
    assert_eq!(s, replay);
    s.run_until(210_000_000).unwrap();
    let edges: Vec<_> = s
        .pad_edges()
        .iter()
        .filter(|e| e.port == PortId::B && e.pin == 12 && e.state.output_enabled)
        .map(|e| (e.tick, e.state.high))
        .collect();
    // Enabling the output low precedes the first level transition.
    assert_eq!(edges.first().map(|e| e.1), Some(false));
    let edges = &edges[1..];
    eprintln!("{edges:?}");
    while stepped.now < 210_000_000 {
        stepped.step_one().unwrap()
    }
    assert_eq!(s, stepped);
    assert_eq!(
        edges.iter().map(|e| e.1).collect::<Vec<_>>(),
        expected["levels"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_bool().unwrap())
            .collect::<Vec<_>>(),
        "{edges:?}"
    );
    for pair in edges.windows(2) {
        assert!(
            (pair[1].0 - pair[0].0)
                .abs_diff(expected["interval_ticks"].as_integer().unwrap() as u64)
                < 48000,
            "{edges:?}"
        );
    }
}

#[test]
fn exti_firmware() {
    let Some(mut s) = firmware("exti") else {
        return;
    };
    s.run_until(1_000_000).unwrap();
    for high in [true, false] {
        s.drive_pad(PortId::C, 3, if high { Drive::High } else { Drive::Low })
            .unwrap();
        s.run_until(s.now + 500_000).unwrap();
        assert_eq!(
            s.pad(PortId::B, 12).unwrap(),
            Pad {
                high,
                output_enabled: true
            }
        );
    }
}
