//! Exact firmware observations keyed by bytes loaded from the ELF.

use crate::elf_fingerprint;

/// Expected values for one cross-compiler build of a firmware image.
pub struct KnownBuild<'a> {
    pub fingerprint: &'a str,
    pub toolchain: &'a str,
    pub values: &'a [(&'a str, u64)],
}

/// Check exact values for known firmware and show a pasteable entry for new builds.
pub fn check(test: &str, elf: &[u8], known: &[KnownBuild<'_>], observed: &[(&str, u64)]) {
    let fingerprint = elf_fingerprint::loaded_elf(elf).expect("firmware ELF fingerprint");
    if let Some(build) = known.iter().find(|build| build.fingerprint == fingerprint) {
        assert_eq!(
            build.values.len(),
            observed.len(),
            "{test}: pin count for {fingerprint} ({})",
            build.toolchain
        );
        for &(name, expected) in build.values {
            let value = observed
                .iter()
                .find(|&&(key, _)| key == name)
                .unwrap_or_else(|| {
                    panic!(
                        "{test}: missing observation {name} for {fingerprint} ({})",
                        build.toolchain
                    )
                });
            assert_eq!(
                value.1, expected,
                "{test}: {name} for {fingerprint} ({})",
                build.toolchain
            );
        }
        return;
    }
    eprintln!("{test}: unknown firmware fingerprint {fingerprint}; add this KnownBuild entry:");
    eprintln!("KnownBuild {{ fingerprint: \"{fingerprint}\", toolchain: \"TOOLCHAIN\", values: &[");
    for &(name, value) in observed {
        eprintln!("    (\"{name}\", {value}),");
    }
    eprintln!("] }},");
    assert_ne!(
        std::env::var("ESSIUN_REQUIRE_PINNED_FIRMWARE").as_deref(),
        Ok("1"),
        "{test}: unknown firmware fingerprint {fingerprint}"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn elf() -> Vec<u8> {
        let mut elf = vec![0; 52];
        elf[..6].copy_from_slice(&[0x7f, b'E', b'L', b'F', 1, 1]);
        elf[42..44].copy_from_slice(&32_u16.to_le_bytes());
        elf
    }

    #[test]
    fn known_build_checks_names_and_values() {
        let elf = elf();
        let fingerprint = elf_fingerprint::loaded_elf(&elf).unwrap();
        let known = [KnownBuild {
            fingerprint: &fingerprint,
            toolchain: "test",
            values: &[("edge", 7)],
        }];
        check("test", &elf, &known, &[("edge", 7)]);
        assert!(std::panic::catch_unwind(|| check("test", &elf, &known, &[("edge", 8)])).is_err());
        assert!(std::panic::catch_unwind(|| check("test", &elf, &known, &[("other", 7)])).is_err());
    }

    #[test]
    fn unknown_build_is_allowed_without_strict_mode() {
        if std::env::var("ESSIUN_REQUIRE_PINNED_FIRMWARE").as_deref() != Ok("1") {
            check("test", &elf(), &[], &[("edge", 7)]);
        }
    }
}
