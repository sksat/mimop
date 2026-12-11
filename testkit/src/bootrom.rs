use std::path::PathBuf;

/// Path supplied for opt-in tests of the licensed RP2040 mask ROM.
pub fn supplied_rp2040_rom() -> Option<PathBuf> {
    match std::env::var_os("ESSIUN_RP2040_BOOTROM") {
        Some(path) => Some(PathBuf::from(path)),
        None if std::env::var("ESSIUN_REQUIRE_BOOTROM").as_deref() == Ok("1") => {
            panic!("ESSIUN_REQUIRE_BOOTROM=1 requires ESSIUN_RP2040_BOOTROM")
        }
        None => {
            eprintln!("skipping real RP2040 ROM test: ESSIUN_RP2040_BOOTROM is unset");
            None
        }
    }
}

/// Path supplied for opt-in RP2350 A4 mask ROM tests.
pub fn supplied_rp2350_rom() -> Option<PathBuf> {
    match std::env::var_os("ESSIUN_RP2350_BOOTROM") {
        Some(path) => Some(PathBuf::from(path)),
        None if std::env::var("ESSIUN_REQUIRE_BOOTROM").as_deref() == Ok("1") => {
            panic!("ESSIUN_REQUIRE_BOOTROM=1 requires ESSIUN_RP2350_BOOTROM")
        }
        None => {
            eprintln!("skipping real RP2350 ROM test: ESSIUN_RP2350_BOOTROM is unset");
            None
        }
    }
}
