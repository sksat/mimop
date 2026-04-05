//! Evaluator for the Layer 2 assertion expression DSL (Phase S-3).
//!
//! Walks an [`Expr`] tree against an [`AssertContext`] and produces a
//! [`Value`] (or an error). The evaluator is strictly typed: `Int` and
//! `Bool` do not implicitly convert. Integer arithmetic uses wrapping
//! semantics over `u64` (matching the DSL's stated scope — see the
//! module docs on [`super`]). Division by zero is an error, not a panic.

use crate::assert_dsl::{AssertContext, AssertError, BinOp, Expr, UnOp, Value};

/// Evaluate `expr` against `ctx`.
pub fn eval_expr<C: AssertContext + ?Sized>(expr: &Expr, ctx: &C) -> Result<Value, AssertError> {
    match expr {
        Expr::Int(v) => Ok(Value::Int(*v)),
        Expr::Bool(b) => Ok(Value::Bool(*b)),
        Expr::Var(name) => ctx
            .lookup_var(name)
            .ok_or_else(|| AssertError::new(format!("unknown variable '{}'", name))),
        Expr::MemoryAccess { width, addr } => {
            let addr_val = eval_expr(addr, ctx)?;
            let addr_int = expect_int(addr_val, "memory address")?;
            let raw = ctx.lookup_memory(addr_int, *width).ok_or_else(|| {
                AssertError::new(format!(
                    "memory access {:?}[0x{:X}] out of range or unreadable",
                    width, addr_int
                ))
            })?;
            Ok(Value::Int(raw))
        }
        Expr::Unary { op, rhs } => {
            let v = eval_expr(rhs, ctx)?;
            eval_unary(*op, v)
        }
        Expr::Binary { op, lhs, rhs } => {
            // Short-circuit for logical &&/||.
            match op {
                BinOp::And => {
                    let l = expect_bool(eval_expr(lhs, ctx)?, "left of '&&'")?;
                    if !l {
                        return Ok(Value::Bool(false));
                    }
                    let r = expect_bool(eval_expr(rhs, ctx)?, "right of '&&'")?;
                    return Ok(Value::Bool(r));
                }
                BinOp::Or => {
                    let l = expect_bool(eval_expr(lhs, ctx)?, "left of '||'")?;
                    if l {
                        return Ok(Value::Bool(true));
                    }
                    let r = expect_bool(eval_expr(rhs, ctx)?, "right of '||'")?;
                    return Ok(Value::Bool(r));
                }
                _ => {}
            }
            let l = eval_expr(lhs, ctx)?;
            let r = eval_expr(rhs, ctx)?;
            eval_binary(*op, l, r)
        }
    }
}

fn eval_unary(op: UnOp, v: Value) -> Result<Value, AssertError> {
    match (op, v) {
        (UnOp::Not, Value::Bool(b)) => Ok(Value::Bool(!b)),
        (UnOp::Neg, Value::Int(i)) => Ok(Value::Int(0u64.wrapping_sub(i))),
        (UnOp::BitNot, Value::Int(i)) => Ok(Value::Int(!i)),
        (UnOp::Not, Value::Int(_)) => Err(AssertError::new(
            "'!' requires bool operand (use '~' for bitwise not)",
        )),
        (UnOp::Neg | UnOp::BitNot, Value::Bool(_)) => {
            Err(AssertError::new("unary '-' / '~' require int operand"))
        }
    }
}

fn eval_binary(op: BinOp, l: Value, r: Value) -> Result<Value, AssertError> {
    use BinOp::*;
    match op {
        // Equality: allow same-typed pairs.
        Eq => match (l, r) {
            (Value::Int(a), Value::Int(b)) => Ok(Value::Bool(a == b)),
            (Value::Bool(a), Value::Bool(b)) => Ok(Value::Bool(a == b)),
            _ => Err(AssertError::new("'==' operand type mismatch")),
        },
        Ne => match (l, r) {
            (Value::Int(a), Value::Int(b)) => Ok(Value::Bool(a != b)),
            (Value::Bool(a), Value::Bool(b)) => Ok(Value::Bool(a != b)),
            _ => Err(AssertError::new("'!=' operand type mismatch")),
        },
        // Comparisons: int only.
        Lt | Le | Gt | Ge => {
            let a = expect_int(l, "comparison lhs")?;
            let b = expect_int(r, "comparison rhs")?;
            Ok(Value::Bool(match op {
                Lt => a < b,
                Le => a <= b,
                Gt => a > b,
                Ge => a >= b,
                _ => unreachable!(),
            }))
        }
        // Arithmetic: int only, wrapping.
        Add | Sub | Mul | Div => {
            let a = expect_int(l, "arithmetic lhs")?;
            let b = expect_int(r, "arithmetic rhs")?;
            let out = match op {
                Add => a.wrapping_add(b),
                Sub => a.wrapping_sub(b),
                Mul => a.wrapping_mul(b),
                Div => {
                    if b == 0 {
                        return Err(AssertError::new("division by zero"));
                    }
                    a / b
                }
                _ => unreachable!(),
            };
            Ok(Value::Int(out))
        }
        // Bitwise: int only.
        BitAnd | BitOr | BitXor => {
            let a = expect_int(l, "bitwise lhs")?;
            let b = expect_int(r, "bitwise rhs")?;
            Ok(Value::Int(match op {
                BitAnd => a & b,
                BitOr => a | b,
                BitXor => a ^ b,
                _ => unreachable!(),
            }))
        }
        // Shifts: int only, mask shift amount to [0, 63] like Rust's
        // `wrapping_shl` / `wrapping_shr` to avoid UB on out-of-range.
        Shl | Shr => {
            let a = expect_int(l, "shift lhs")?;
            let b = expect_int(r, "shift rhs")?;
            let amount = (b & 63) as u32;
            Ok(Value::Int(match op {
                Shl => a.wrapping_shl(amount),
                Shr => a.wrapping_shr(amount),
                _ => unreachable!(),
            }))
        }
        // Handled above with short-circuit evaluation.
        And | Or => unreachable!("short-circuit ops handled in eval_expr"),
    }
}

fn expect_int(v: Value, ctx: &str) -> Result<u64, AssertError> {
    match v {
        Value::Int(i) => Ok(i),
        Value::Bool(_) => Err(AssertError::new(format!("{} expects int, got bool", ctx))),
    }
}

fn expect_bool(v: Value, ctx: &str) -> Result<bool, AssertError> {
    match v {
        Value::Bool(b) => Ok(b),
        Value::Int(_) => Err(AssertError::new(format!("{} expects bool, got int", ctx))),
    }
}

/// Parse + evaluate in one step. Convenience wrapper used by tests and
/// simple CLI paths. Production CLI code should parse once at startup
/// and reuse the [`Expr`] across invocations.
pub fn parse_and_eval<C: AssertContext + ?Sized>(src: &str, ctx: &C) -> Result<Value, AssertError> {
    let expr = crate::assert_dsl::parse(src)?;
    eval_expr(&expr, ctx)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assert_dsl::MemWidth;
    use std::collections::HashMap;

    /// Test-only context backed by a pair of `HashMap`s.
    struct TestCtx {
        vars: HashMap<String, Value>,
        mem_u32: HashMap<u64, u32>,
        mem_u8: HashMap<u64, u8>,
    }

    impl TestCtx {
        fn new() -> Self {
            Self {
                vars: HashMap::new(),
                mem_u32: HashMap::new(),
                mem_u8: HashMap::new(),
            }
        }
    }

    impl AssertContext for TestCtx {
        fn lookup_var(&self, name: &str) -> Option<Value> {
            self.vars.get(name).copied()
        }

        fn lookup_memory(&self, addr: u64, width: MemWidth) -> Option<u64> {
            match width {
                MemWidth::U8 => self.mem_u8.get(&addr).copied().map(u64::from),
                MemWidth::U32 => self.mem_u32.get(&addr).copied().map(u64::from),
                _ => None,
            }
        }
    }

    fn eval(src: &str, ctx: &TestCtx) -> Result<Value, AssertError> {
        parse_and_eval(src, ctx)
    }

    #[test]
    fn simple_equality_of_registers() {
        let mut ctx = TestCtx::new();
        ctx.vars.insert("r0".to_string(), Value::Int(42));
        assert_eq!(eval("r0 == 42", &ctx).unwrap(), Value::Bool(true));
        assert_eq!(eval("r0 != 42", &ctx).unwrap(), Value::Bool(false));
        assert_eq!(eval("r0 < 100", &ctx).unwrap(), Value::Bool(true));
        assert_eq!(eval("r0 > 100", &ctx).unwrap(), Value::Bool(false));
    }

    #[test]
    fn memory_access_u32() {
        let mut ctx = TestCtx::new();
        ctx.mem_u32.insert(0x2001_0000, 0xDEAD_BEEF);
        assert_eq!(
            eval("memory_u32[0x20010000] == 0xDEADBEEF", &ctx).unwrap(),
            Value::Bool(true)
        );
    }

    #[test]
    fn memory_access_unreadable_errors() {
        let ctx = TestCtx::new();
        let err = eval("memory_u32[0x20010000] == 0", &ctx).unwrap_err();
        assert!(err.message.contains("out of range"));
    }

    #[test]
    fn halted_boolean() {
        let mut ctx = TestCtx::new();
        ctx.vars.insert("halted".to_string(), Value::Bool(false));
        assert_eq!(eval("!halted", &ctx).unwrap(), Value::Bool(true));
        assert_eq!(eval("halted == false", &ctx).unwrap(), Value::Bool(true));
    }

    #[test]
    fn arithmetic_and_bitwise() {
        let ctx = TestCtx::new();
        assert_eq!(eval("1 + 2 * 3", &ctx).unwrap(), Value::Int(7));
        assert_eq!(eval("(1 + 2) * 3", &ctx).unwrap(), Value::Int(9));
        assert_eq!(eval("0xFF & 0x0F", &ctx).unwrap(), Value::Int(0x0F));
        assert_eq!(eval("1 << 4", &ctx).unwrap(), Value::Int(16));
    }

    #[test]
    fn bitwise_not_with_literal() {
        let ctx = TestCtx::new();
        // ~0 should give u64::MAX
        assert_eq!(eval("~0", &ctx).unwrap(), Value::Int(u64::MAX));
    }

    #[test]
    fn short_circuit_and() {
        // Left side false → right side must not be evaluated (so an
        // undefined variable on the right must not trigger an error).
        let mut ctx = TestCtx::new();
        ctx.vars.insert("halted".to_string(), Value::Bool(false));
        assert_eq!(
            eval("halted && undefined_var == 1", &ctx).unwrap(),
            Value::Bool(false)
        );
    }

    #[test]
    fn short_circuit_or() {
        let mut ctx = TestCtx::new();
        ctx.vars.insert("halted".to_string(), Value::Bool(true));
        assert_eq!(
            eval("halted || undefined_var == 1", &ctx).unwrap(),
            Value::Bool(true)
        );
    }

    #[test]
    fn type_error_bool_vs_int() {
        let ctx = TestCtx::new();
        let err = eval("true == 1", &ctx).unwrap_err();
        assert!(err.message.contains("type mismatch"));
    }

    #[test]
    fn type_error_int_logical_not() {
        let ctx = TestCtx::new();
        let err = eval("!0", &ctx).unwrap_err();
        assert!(err.message.contains("'!'"));
    }

    #[test]
    fn division_by_zero_errors() {
        let ctx = TestCtx::new();
        let err = eval("10 / 0", &ctx).unwrap_err();
        assert!(err.message.contains("division by zero"));
    }

    #[test]
    fn unknown_variable_errors() {
        let ctx = TestCtx::new();
        let err = eval("foo == 1", &ctx).unwrap_err();
        assert!(err.message.contains("unknown variable"));
    }

    #[test]
    fn compound_expression() {
        let mut ctx = TestCtx::new();
        ctx.vars.insert("r0".to_string(), Value::Int(42));
        ctx.vars.insert("halted".to_string(), Value::Bool(false));
        ctx.mem_u32.insert(0x2001_0000, 42);
        let ok = eval("r0 == 42 && memory_u32[0x20010000] == 42 && !halted", &ctx).unwrap();
        assert_eq!(ok, Value::Bool(true));
    }

    #[test]
    fn shift_amount_masked_to_63() {
        let ctx = TestCtx::new();
        // shifting by 64 is undefined in Rust; our evaluator masks to 63.
        assert_eq!(eval("1 << 64", &ctx).unwrap(), Value::Int(1));
    }
}
