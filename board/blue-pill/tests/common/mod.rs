use essiun_blue_pill::BluePillSystem;
use essiun_stm32f103::gpio::PortId;
use essiun_testkit::firmware_pins::{KnownBuild, check};

/// Panic locations contain registry paths in PT_LOAD. Both builds have the
/// same timing, including when rustc maps the registry to the CI path.
pub fn check_rust(
    name: &str,
    elf: &[u8],
    local: &str,
    ci: &str,
    values: &[(&str, u64)],
    observed: &[(&str, u64)],
) {
    let builds = [
        KnownBuild {
            fingerprint: local,
            toolchain: "rustc 1.90.0 (1159e78c4 2025-09-14), Arch Linux local CARGO_HOME",
            values,
        },
        KnownBuild {
            fingerprint: ci,
            toolchain: "rustc 1.90.0 (1159e78c4 2025-09-14), CI CARGO_HOME=/home/runner/.cargo",
            values,
        },
    ];
    check(name, elf, &builds, observed);
}

pub fn led_edges(b: &mut BluePillSystem) -> Vec<(u64, bool)> {
    b.soc_mut()
        .bus_mut()
        .take_pad_edges()
        .into_iter()
        .filter(|e| e.port == PortId::C && e.pin == 13)
        .map(|e| (e.tick.0, e.level))
        .collect()
}
