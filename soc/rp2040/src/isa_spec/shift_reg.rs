use super::*;

// ---------------------------------------------------------------------------
// Register-form shifts: LSLS / LSRS / ASRS / RORS (Phase S-2 Step 8)
// ---------------------------------------------------------------------------
//
// All four register-form shifts share the same 2-register layout as
// ANDS/EORS/ORRS/BICS: `Rdn` (both source and destination) + `Rs`
// (shift amount, read as 8-bit low byte). They introduce a new
// predicate shape: **shifter carry-out**.
//
// Per ARM ARM A5.2.2 (`Shift_C`), when the shift amount is 0 the
// operation is a NOP — `Rdn` is unchanged, `APSR.C` is preserved, and
// only `APSR.N`/`APSR.Z` are updated from the unchanged value. When
// the shift amount is >= 1, `APSR.C` is computed from the input value
// and shift count, and the result is written back to `Rdn`. `APSR.V`
// is never touched.
//
// The reference helpers [`lsl_c_u32`], [`lsr_c_u32`], [`asr_c_u32`],
// [`ror_c_u32`] in [`bv`] return `(result, Option<bool>)` where
// `None` means "C unchanged". The properties resolve `None` via
// `pre.apsr.c` to compute the expected post-state C, unifying the
// "compute" and "preserve" paths in a single equality check.
//
// The four specs are structurally identical except for:
// 1. The `base` encoding word (op bits 9-6 change per shift op).
// 2. Which reference helper is called (`lsl_c_u32` vs `lsr_c_u32`
//    vs ...).
// 3. The human-readable property names ("result == Rdn << Rs" etc.).
//
// A `shift_spec!` macro factors out the boilerplate; each spec then
// fits in ~25 lines of invocation. See the macro definition immediately
// below for details.

/// Generate a complete register-form shift spec: setup wrapper,
/// property functions, encoding/operand/property arrays, and the
/// public `InstructionSpec` const.
///
/// Macro arguments:
/// - `$name`: the `pub const` identifier (e.g. `LSLS`).
/// - `$spec_name`: human-readable instruction name (string literal).
/// - `$base`: encoding base word (u32 literal).
/// - `$reference`: reference shift helper (`lsl_c_u32`, etc.).
/// - `$op_desc`: a short description like `"Rdn << Rs"` for diagnostics.
///
/// The macro is file-local and expands into ~12 items per invocation.
macro_rules! shift_spec {
    (
        $name:ident,
        $name_str:expr,
        $base:expr,
        $reference:ident,
        $op_desc:expr,
        $setup_fn:ident,
        $prop_result:ident,
        $prop_n:ident,
        $prop_z:ident,
        $prop_c:ident,
        $encoding_const:ident,
        $operands_const:ident,
        $properties_const:ident $(,)?
    ) => {
        fn $setup_fn(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
            setup_reg2(state, ops);
        }

        fn $prop_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
            let rdn = ops[0] as usize;
            let rs = ops[1] as usize;
            let (expected, _) = $reference(pre.reg.r[rdn], pre.reg.r[rs]);
            if post.reg.r[rdn] == expected {
                Ok(())
            } else {
                Err(PropFailure::new(concat!(
                    $name_str,
                    " result mismatch (",
                    $op_desc,
                    ")"
                )))
            }
        }

        fn $prop_n(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
            let rdn = ops[0] as usize;
            let rs = ops[1] as usize;
            let (result, _) = $reference(pre.reg.r[rdn], pre.reg.r[rs]);
            let (n, _) = nz_u32(result);
            if post.reg.apsr.n == n {
                Ok(())
            } else {
                Err(PropFailure::new(concat!($name_str, " N flag mismatch")))
            }
        }

        fn $prop_z(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
            let rdn = ops[0] as usize;
            let rs = ops[1] as usize;
            let (result, _) = $reference(pre.reg.r[rdn], pre.reg.r[rs]);
            let (_, z) = nz_u32(result);
            if post.reg.apsr.z == z {
                Ok(())
            } else {
                Err(PropFailure::new(concat!($name_str, " Z flag mismatch")))
            }
        }

        fn $prop_c(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
            let rdn = ops[0] as usize;
            let rs = ops[1] as usize;
            // `c_opt == None` means "C preserved"; resolve via pre.apsr.c
            // so the property unifies the compute-vs-preserve paths.
            let (_, c_opt) = $reference(pre.reg.r[rdn], pre.reg.r[rs]);
            let expected_c = c_opt.unwrap_or(pre.reg.apsr.c);
            if post.reg.apsr.c == expected_c {
                Ok(())
            } else {
                Err(PropFailure::new(concat!(
                    $name_str,
                    " C flag mismatch (shift carry-out or preservation)"
                )))
            }
        }

        const $encoding_const: Encoding = Encoding {
            base: $base,
            width: 2,
            operand_fields: &[
                OperandField {
                    name: "Rdn",
                    bits: &[BitRange { lsb: 0, width: 3 }],
                },
                OperandField {
                    name: "Rs",
                    bits: &[BitRange { lsb: 3, width: 3 }],
                },
            ],
        };

        const $operands_const: &[OperandDef] = &[
            OperandDef {
                name: "Rdn",
                kind: OperandKind::Register { max: 7 },
            },
            OperandDef {
                name: "Rs",
                kind: OperandKind::Register { max: 7 },
            },
            OperandDef {
                name: "init_Rdn",
                kind: OperandKind::Immediate {
                    min: 0,
                    max: u32::MAX as u64,
                },
            },
            OperandDef {
                name: "init_Rs",
                kind: OperandKind::Immediate {
                    min: 0,
                    max: u32::MAX as u64,
                },
            },
        ];

        const $properties_const: &[Property<CpuState>] = &[
            Property {
                name: concat!("result == ", $op_desc),
                check: PropertyCheck::Custom($prop_result),
            },
            Property {
                name: "N == bit31(result)",
                check: PropertyCheck::Custom($prop_n),
            },
            Property {
                name: "Z == (result == 0)",
                check: PropertyCheck::Custom($prop_z),
            },
            Property {
                name: "C == shift carry-out (or preserved if shift == 0)",
                check: PropertyCheck::Custom($prop_c),
            },
            Property {
                name: "V unchanged",
                check: PropertyCheck::FlagUnchanged(FLAG_V),
            },
            Property {
                name: "PC advances by 2",
                check: PropertyCheck::PcAdvanceBytes(2),
            },
        ];

        #[doc = concat!("RP2040 Thumb-16 `", $name_str, "` register-form shift specification.")]
        pub const $name: InstructionSpec<CpuState> = InstructionSpec {
            name: $name_str,
            encoding: $encoding_const,
            operands: $operands_const,
            setup: $setup_fn,
            execute: execute_thumb16,
            properties: $properties_const,
        };
    };
}

shift_spec!(
    LSLS,
    "LSLS (Thumb-16, register)",
    0x0000_4080,
    lsl_c_u32,
    "Rdn << (Rs & 0xFF)",
    setup_lsls,
    prop_lsls_result,
    prop_lsls_flag_n,
    prop_lsls_flag_z,
    prop_lsls_flag_c,
    LSLS_ENCODING,
    LSLS_OPERANDS,
    LSLS_PROPERTIES,
);

shift_spec!(
    LSRS,
    "LSRS (Thumb-16, register)",
    0x0000_40C0,
    lsr_c_u32,
    "Rdn >> (Rs & 0xFF)",
    setup_lsrs,
    prop_lsrs_result,
    prop_lsrs_flag_n,
    prop_lsrs_flag_z,
    prop_lsrs_flag_c,
    LSRS_ENCODING,
    LSRS_OPERANDS,
    LSRS_PROPERTIES,
);

shift_spec!(
    ASRS,
    "ASRS (Thumb-16, register)",
    0x0000_4100,
    asr_c_u32,
    "(Rdn as i32) >> (Rs & 0xFF)",
    setup_asrs,
    prop_asrs_result,
    prop_asrs_flag_n,
    prop_asrs_flag_z,
    prop_asrs_flag_c,
    ASRS_ENCODING,
    ASRS_OPERANDS,
    ASRS_PROPERTIES,
);

shift_spec!(
    RORS,
    "RORS (Thumb-16, register)",
    0x0000_41C0,
    ror_c_u32,
    "Rdn.rotate_right((Rs & 0xFF) & 31)",
    setup_rors,
    prop_rors_result,
    prop_rors_flag_n,
    prop_rors_flag_z,
    prop_rors_flag_c,
    RORS_ENCODING,
    RORS_OPERANDS,
    RORS_PROPERTIES,
);
