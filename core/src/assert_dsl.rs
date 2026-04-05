//! Layer 2: firmware assertion expression DSL (Phase S, §13.7).
//!
//! A small Rust-like expression language for post-execution state
//! assertions, shared between CLI (`--assert <expr>`), fixture-driven
//! tests, and future Phase G backends. See DESIGN.md §11.4 and §13.7.
//!
//! # Scope
//!
//! - **Variables**: `r0`..`r15`, `sp`, `lr`, `pc`, `halted`, and SoC-specific
//!   names provided by the [`AssertContext`] implementer.
//! - **Memory**: `memory_u8[addr]`, `memory_u16[addr]`, `memory_u32[addr]`,
//!   `memory_u64[addr]` where `addr` is any integer expression.
//! - **Operators**: `==`, `!=`, `<`, `<=`, `>`, `>=`, `+`, `-`, `*`, `/`,
//!   `&&`, `||`, `!`, `&`, `|`, `^`, `<<`, `>>`, unary `-`, unary `~`.
//! - **Literals**: decimal integers (`42`), hex (`0xDEADBEEF`), `true`,
//!   `false`.
//!
//! # Non-scope
//!
//! - Loops, conditionals, bindings: the DSL is pure expression, not a
//!   mini-language.
//! - Floating point: not needed for integer CPU state.
//! - User-defined functions: not needed in Phase S-3.
//!
//! # Phase S-0 status
//!
//! AST types and [`AssertContext`] trait only. [`parse`] and [`eval`] are
//! `unimplemented!()` stubs; full lexer/parser/evaluator is the Phase S-3
//! deliverable.

use core::fmt;

// ---------------------------------------------------------------------------
// AST
// ---------------------------------------------------------------------------

/// Assertion expression AST.
#[derive(Debug, Clone)]
pub enum Expr {
    /// Integer literal.
    Int(u64),
    /// Boolean literal.
    Bool(bool),
    /// Variable reference (e.g., "r0", "pc", "halted").
    Var(String),
    /// Memory access: `memory_<width>[addr]`.
    MemoryAccess { width: MemWidth, addr: Box<Expr> },
    /// Binary operation.
    Binary {
        op: BinOp,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
    },
    /// Unary operation.
    Unary { op: UnOp, rhs: Box<Expr> },
}

/// Memory access width selector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemWidth {
    U8,
    U16,
    U32,
    U64,
}

/// Binary operator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    // Comparison
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    // Arithmetic
    Add,
    Sub,
    Mul,
    Div,
    // Logical
    And,
    Or,
    // Bitwise
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
}

/// Unary operator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnOp {
    /// Logical not (`!`).
    Not,
    /// Arithmetic negation (`-`).
    Neg,
    /// Bitwise not (`~`).
    BitNot,
}

// ---------------------------------------------------------------------------
// Values
// ---------------------------------------------------------------------------

/// Runtime value produced by evaluating an [`Expr`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Value {
    Int(u64),
    Bool(bool),
}

// ---------------------------------------------------------------------------
// Evaluation context
// ---------------------------------------------------------------------------

/// Context providing variable and memory lookups to the evaluator.
///
/// Implementers: the CLI provides an adapter over `Rp2040System` /
/// `Atmega328pSystem` that resolves `r0`..`r15`, `pc`, `halted`, and
/// other SoC-specific names.
pub trait AssertContext {
    /// Look up a variable by name. Returns `None` if the name is not
    /// recognized by this context.
    fn lookup_var(&self, name: &str) -> Option<Value>;

    /// Look up memory at `addr` with the given width. Returns `None` if
    /// the address is unmapped or unreadable.
    fn lookup_memory(&self, addr: u64, width: MemWidth) -> Option<u64>;
}

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// Parse / evaluation error.
#[derive(Debug, Clone)]
pub struct AssertError {
    pub message: String,
}

impl AssertError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for AssertError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for AssertError {}

// ---------------------------------------------------------------------------
// Parser and evaluator (stubs)
// ---------------------------------------------------------------------------

/// Parse an assertion expression from source text.
///
/// Phase S-0: stub. Full parser is an S-3 deliverable.
pub fn parse(_src: &str) -> Result<Expr, AssertError> {
    unimplemented!("assert_dsl::parse is a Phase S-3 deliverable")
}

/// Evaluate an assertion expression against a context.
///
/// Phase S-0: stub. Full evaluator is an S-3 deliverable.
pub fn eval<C: AssertContext>(_expr: &Expr, _ctx: &C) -> Result<Value, AssertError> {
    unimplemented!("assert_dsl::eval is a Phase S-3 deliverable")
}
