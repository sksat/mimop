//! Policy for tests that build firmware at run time.
//!
//! An absent toolchain skips locally and panics when `MIMOP_REQUIRE_FIRMWARE=1`
//! (CI). Once the toolchain is present, a failing firmware build always panics;
//! see [`crate::firmware`].

pub fn require_toolchain_or_skip(reason: &str) {
    if std::env::var("MIMOP_REQUIRE_FIRMWARE").as_deref() == Ok("1") {
        panic!("{reason}");
    }
    eprintln!("skipping: {reason}");
}
