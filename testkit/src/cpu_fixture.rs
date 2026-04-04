use serde::Deserialize;
use std::fmt;

/// Top-level structure of a CPU test fixture TOML file.
#[derive(Debug, Clone, Deserialize)]
pub struct CpuTestFile {
    pub test: Vec<CpuTestCase>,
}

/// A single CPU instruction test case.
#[derive(Debug, Clone, Deserialize)]
pub struct CpuTestCase {
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// Raw Thumb instruction encoding (array of u16 half-words).
    pub instruction: Vec<u16>,
    /// Initial CPU state before execution.
    pub initial: CpuState,
    /// Expected CPU state after execution. Only `Some` fields are checked.
    pub expected: CpuState,
}

/// CPU register and memory state. `None` fields use defaults (initial) or
/// are not checked (expected).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct CpuState {
    pub r0: Option<u32>,
    pub r1: Option<u32>,
    pub r2: Option<u32>,
    pub r3: Option<u32>,
    pub r4: Option<u32>,
    pub r5: Option<u32>,
    pub r6: Option<u32>,
    pub r7: Option<u32>,
    pub r8: Option<u32>,
    pub r9: Option<u32>,
    pub r10: Option<u32>,
    pub r11: Option<u32>,
    pub r12: Option<u32>,
    /// Stack pointer (R13). Default: 0x20040000
    pub sp: Option<u32>,
    /// Link register (R14).
    pub lr: Option<u32>,
    /// Program counter (R15).
    pub pc: Option<u32>,
    /// APSR flags.
    #[serde(default)]
    pub flags: Option<ApsrFlags>,
    /// BASEPRI register (Cortex-M33). M0+ fixtures omit this.
    #[serde(default)]
    pub basepri: Option<u8>,
    /// FAULTMASK register (Cortex-M33). M0+ fixtures omit this.
    #[serde(default)]
    pub faultmask: Option<bool>,
    /// PRIMASK register (single bit: 0 = interrupts enabled, 1 = masked).
    #[serde(default)]
    pub primask: Option<bool>,
    /// CONTROL register (2 bits on M0+, 4 bits on M33: nPRIV, SPSEL, FPCA, SFPA).
    #[serde(default)]
    pub control: Option<u8>,
    /// Memory regions to load (initial) or check (expected).
    #[serde(default)]
    pub memory: Vec<MemoryRegion>,
}

/// Application Program Status Register flags.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ApsrFlags {
    pub n: Option<bool>,
    pub z: Option<bool>,
    pub c: Option<bool>,
    pub v: Option<bool>,
    /// Saturation flag (Cortex-M33 DSP). M0+ fixtures omit this.
    #[serde(default)]
    pub q: Option<bool>,
    /// GE[3:0] bits (Cortex-M33 SIMD/DSP). M0+ fixtures omit this.
    #[serde(default)]
    pub ge: Option<u8>,
}

/// A memory region with hex-encoded data.
#[derive(Debug, Clone, Deserialize)]
pub struct MemoryRegion {
    pub address: u32,
    /// Hex-encoded bytes (2 hex chars per byte, e.g. "2A20").
    pub data: String,
}

impl MemoryRegion {
    /// Decode the hex data string into bytes.
    pub fn decode_data(&self) -> Result<Vec<u8>, String> {
        let s = &self.data;
        if !s.len().is_multiple_of(2) {
            return Err(format!("hex data has odd length: {}", s.len()));
        }
        (0..s.len())
            .step_by(2)
            .map(|i| {
                u8::from_str_radix(&s[i..i + 2], 16)
                    .map_err(|e| format!("invalid hex at offset {}: {}", i, e))
            })
            .collect()
    }
}

/// Load a CPU test fixture from a TOML string.
pub fn load_cpu_tests(toml_str: &str) -> Result<CpuTestFile, toml::de::Error> {
    toml::from_str(toml_str)
}

/// A single field mismatch in a CPU state comparison.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StateMismatch {
    pub field: String,
    pub expected: String,
    pub actual: String,
}

impl fmt::Display for StateMismatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}: expected {}, got {}",
            self.field, self.expected, self.actual
        )
    }
}

/// Compare an actual CPU state against expected values.
/// Only fields that are `Some` in `expected` are checked.
/// Returns a list of mismatches (empty = pass).
pub fn compare_cpu_state(expected: &CpuState, actual: &CpuState) -> Vec<StateMismatch> {
    let mut mismatches = Vec::new();

    macro_rules! check_reg {
        ($field:ident, $name:expr) => {
            if let Some(exp) = expected.$field {
                let act = actual.$field.unwrap_or(0);
                if exp != act {
                    mismatches.push(StateMismatch {
                        field: $name.to_string(),
                        expected: format!("0x{:08X}", exp),
                        actual: format!("0x{:08X}", act),
                    });
                }
            }
        };
    }

    check_reg!(r0, "r0");
    check_reg!(r1, "r1");
    check_reg!(r2, "r2");
    check_reg!(r3, "r3");
    check_reg!(r4, "r4");
    check_reg!(r5, "r5");
    check_reg!(r6, "r6");
    check_reg!(r7, "r7");
    check_reg!(r8, "r8");
    check_reg!(r9, "r9");
    check_reg!(r10, "r10");
    check_reg!(r11, "r11");
    check_reg!(r12, "r12");
    check_reg!(sp, "sp");
    check_reg!(lr, "lr");
    check_reg!(pc, "pc");

    if let Some(ref exp_flags) = expected.flags {
        let act_flags = actual.flags.as_ref();

        macro_rules! check_flag {
            ($flag:ident, $name:expr) => {
                if let Some(exp) = exp_flags.$flag {
                    let act = act_flags.and_then(|f| f.$flag).unwrap_or(false);
                    if exp != act {
                        mismatches.push(StateMismatch {
                            field: $name.to_string(),
                            expected: format!("{}", exp),
                            actual: format!("{}", act),
                        });
                    }
                }
            };
        }

        check_flag!(n, "N");
        check_flag!(z, "Z");
        check_flag!(c, "C");
        check_flag!(v, "V");
        check_flag!(q, "Q");

        // GE[3:0] uses u8, not bool
        if let Some(exp) = exp_flags.ge {
            let act = act_flags.and_then(|f| f.ge).unwrap_or(0);
            if exp != act {
                mismatches.push(StateMismatch {
                    field: "GE".to_string(),
                    expected: format!("0x{:X}", exp),
                    actual: format!("0x{:X}", act),
                });
            }
        }
    }

    // BASEPRI (Cortex-M33)
    if let Some(exp) = expected.basepri {
        let act = actual.basepri.unwrap_or(0);
        if exp != act {
            mismatches.push(StateMismatch {
                field: "basepri".to_string(),
                expected: format!("0x{:02X}", exp),
                actual: format!("0x{:02X}", act),
            });
        }
    }

    // FAULTMASK (Cortex-M33)
    if let Some(exp) = expected.faultmask {
        let act = actual.faultmask.unwrap_or(false);
        if exp != act {
            mismatches.push(StateMismatch {
                field: "faultmask".to_string(),
                expected: format!("{}", exp),
                actual: format!("{}", act),
            });
        }
    }

    // PRIMASK
    if let Some(exp) = expected.primask {
        let act = actual.primask.unwrap_or(false);
        if exp != act {
            mismatches.push(StateMismatch {
                field: "primask".to_string(),
                expected: format!("{}", exp),
                actual: format!("{}", act),
            });
        }
    }

    // CONTROL
    if let Some(exp) = expected.control {
        let act = actual.control.unwrap_or(0);
        if exp != act {
            mismatches.push(StateMismatch {
                field: "control".to_string(),
                expected: format!("0x{:02X}", exp),
                actual: format!("0x{:02X}", act),
            });
        }
    }

    // Compare expected memory regions
    for exp_region in &expected.memory {
        let exp_bytes = match exp_region.decode_data() {
            Ok(b) => b,
            Err(e) => {
                mismatches.push(StateMismatch {
                    field: format!("memory@0x{:08X}", exp_region.address),
                    expected: exp_region.data.clone(),
                    actual: format!("<decode error: {}>", e),
                });
                continue;
            }
        };

        // Find matching region in actual state
        let act_bytes = actual
            .memory
            .iter()
            .find(|r| r.address == exp_region.address)
            .and_then(|r| r.decode_data().ok());

        match act_bytes {
            Some(act) if act == exp_bytes => {}
            Some(act) => {
                mismatches.push(StateMismatch {
                    field: format!("memory@0x{:08X}", exp_region.address),
                    expected: exp_region.data.clone(),
                    actual: hex_encode(&act),
                });
            }
            None => {
                mismatches.push(StateMismatch {
                    field: format!("memory@0x{:08X}", exp_region.address),
                    expected: exp_region.data.clone(),
                    actual: "<missing>".to_string(),
                });
            }
        }
    }

    mismatches
}

/// Encode bytes as uppercase hex string.
fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{:02X}", b)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_TOML: &str = r#"
[[test]]
name = "MOVS R0, #42"
description = "Move immediate to R0"
instruction = [0x202A]

[test.initial]
pc = 0x20000000

[[test.initial.memory]]
address = 0x20000000
data = "2A20"

[test.expected]
r0 = 42
pc = 0x20000002

[test.expected.flags]
n = false
z = false
"#;

    #[test]
    fn parse_sample_fixture() {
        let file = load_cpu_tests(SAMPLE_TOML).unwrap();
        assert_eq!(file.test.len(), 1);

        let tc = &file.test[0];
        assert_eq!(tc.name, "MOVS R0, #42");
        assert_eq!(tc.instruction, vec![0x202A]);
        assert_eq!(tc.initial.pc, Some(0x20000000));
        assert_eq!(tc.expected.r0, Some(42));
        assert_eq!(tc.expected.pc, Some(0x20000002));

        let flags = tc.expected.flags.as_ref().unwrap();
        assert_eq!(flags.n, Some(false));
        assert_eq!(flags.z, Some(false));
        assert_eq!(flags.c, None); // not specified = don't care
    }

    #[test]
    fn parse_initial_memory() {
        let file = load_cpu_tests(SAMPLE_TOML).unwrap();
        let mem = &file.test[0].initial.memory;
        assert_eq!(mem.len(), 1);
        assert_eq!(mem[0].address, 0x20000000);
        assert_eq!(mem[0].decode_data().unwrap(), vec![0x2A, 0x20]);
    }

    #[test]
    fn hex_decode_error() {
        let region = MemoryRegion {
            address: 0,
            data: "ZZ".to_string(),
        };
        assert!(region.decode_data().is_err());
    }

    #[test]
    fn hex_decode_odd_length() {
        let region = MemoryRegion {
            address: 0,
            data: "ABC".to_string(),
        };
        assert!(region.decode_data().is_err());
    }

    #[test]
    fn compare_matching_state() {
        let expected = CpuState {
            r0: Some(42),
            pc: Some(0x20000002),
            ..Default::default()
        };
        let actual = CpuState {
            r0: Some(42),
            pc: Some(0x20000002),
            ..Default::default()
        };
        let mismatches = compare_cpu_state(&expected, &actual);
        assert!(mismatches.is_empty());
    }

    #[test]
    fn compare_mismatching_register() {
        let expected = CpuState {
            r0: Some(42),
            ..Default::default()
        };
        let actual = CpuState {
            r0: Some(99),
            ..Default::default()
        };
        let mismatches = compare_cpu_state(&expected, &actual);
        assert_eq!(mismatches.len(), 1);
        assert_eq!(mismatches[0].field, "r0");
    }

    #[test]
    fn compare_dont_care_fields_ignored() {
        let expected = CpuState {
            r0: Some(42),
            // r1 is None = don't care
            ..Default::default()
        };
        let actual = CpuState {
            r0: Some(42),
            r1: Some(999), // different but not checked
            ..Default::default()
        };
        let mismatches = compare_cpu_state(&expected, &actual);
        assert!(mismatches.is_empty());
    }

    #[test]
    fn compare_flag_mismatch() {
        let expected = CpuState {
            flags: Some(ApsrFlags {
                z: Some(true),
                ..Default::default()
            }),
            ..Default::default()
        };
        let actual = CpuState {
            flags: Some(ApsrFlags {
                z: Some(false),
                ..Default::default()
            }),
            ..Default::default()
        };
        let mismatches = compare_cpu_state(&expected, &actual);
        assert_eq!(mismatches.len(), 1);
        assert_eq!(mismatches[0].field, "Z");
    }

    #[test]
    fn compare_matching_memory() {
        let expected = CpuState {
            memory: vec![MemoryRegion {
                address: 0x20000100,
                data: "BEBAFECA".to_string(),
            }],
            ..Default::default()
        };
        let actual = CpuState {
            memory: vec![MemoryRegion {
                address: 0x20000100,
                data: "BEBAFECA".to_string(),
            }],
            ..Default::default()
        };
        let mismatches = compare_cpu_state(&expected, &actual);
        assert!(mismatches.is_empty());
    }

    #[test]
    fn compare_mismatching_memory() {
        let expected = CpuState {
            memory: vec![MemoryRegion {
                address: 0x20000100,
                data: "BEBAFECA".to_string(),
            }],
            ..Default::default()
        };
        let actual = CpuState {
            memory: vec![MemoryRegion {
                address: 0x20000100,
                data: "00000000".to_string(),
            }],
            ..Default::default()
        };
        let mismatches = compare_cpu_state(&expected, &actual);
        assert_eq!(mismatches.len(), 1);
        assert!(mismatches[0].field.contains("memory@"));
    }

    #[test]
    fn compare_missing_memory() {
        let expected = CpuState {
            memory: vec![MemoryRegion {
                address: 0x20000100,
                data: "BEBAFECA".to_string(),
            }],
            ..Default::default()
        };
        let actual = CpuState::default();
        let mismatches = compare_cpu_state(&expected, &actual);
        assert_eq!(mismatches.len(), 1);
        assert!(mismatches[0].actual.contains("missing"));
    }

    #[test]
    fn parse_multiple_tests() {
        let toml = r#"
[[test]]
name = "MOVS R0, #0"
instruction = [0x2000]
[test.initial]
pc = 0x20000000
[test.expected]
r0 = 0
[test.expected.flags]
z = true

[[test]]
name = "MOVS R1, #255"
instruction = [0x21FF]
[test.initial]
pc = 0x20000000
[test.expected]
r1 = 255
[test.expected.flags]
z = false
"#;
        let file = load_cpu_tests(toml).unwrap();
        assert_eq!(file.test.len(), 2);
        assert_eq!(file.test[0].name, "MOVS R0, #0");
        assert_eq!(file.test[1].name, "MOVS R1, #255");
    }
}
