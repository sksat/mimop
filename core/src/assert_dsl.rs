//! Layer 2: firmware assertion expression DSL (Phase S, §13.7).
//!
//! A small Rust-like expression language for post-execution state
//! assertions, shared between CLI (`--assert <expr>`), fixture-driven
//! tests, and future Phase G backends. See DESIGN.md §11.4 and §13.7.
//!
//! # Grammar
//!
//! ```text
//! expr        := or_expr
//! or_expr     := and_expr  ("||" and_expr)*
//! and_expr    := eq_expr   ("&&" eq_expr)*
//! eq_expr     := rel_expr  (("==" | "!=") rel_expr)*
//! rel_expr    := bor_expr  (("<" | "<=" | ">" | ">=") bor_expr)*
//! bor_expr    := bxor_expr ("|"  bxor_expr)*
//! bxor_expr   := band_expr ("^"  band_expr)*
//! band_expr   := shift_expr ("&" shift_expr)*
//! shift_expr  := add_expr  (("<<" | ">>") add_expr)*
//! add_expr    := mul_expr  (("+" | "-") mul_expr)*
//! mul_expr    := unary    (("*" | "/") unary)*
//! unary       := ("!" | "-" | "~") unary | primary
//! primary     := int_literal | bool_literal | mem_access | ident | "(" expr ")"
//! mem_access  := ("memory_u8" | "memory_u16" | "memory_u32" | "memory_u64")
//!                "[" expr "]"
//! ```
//!
//! Operator precedence (lowest → highest) matches Rust:
//! `||` < `&&` < `== !=` < `< <= > >=` < `|` < `^` < `&` < `<< >>`
//!     < `+ -` < `* /` < unary `! - ~`.
//!
//! # Scope (Phase S-3 v1)
//!
//! - **Variables**: the DSL itself does not bake in any variable names.
//!   The [`AssertContext`] implementer decides which identifiers resolve.
//!   Conventionally: ARM `r0`..`r15`/`sp`/`lr`/`pc`, AVR `r0`..`r31`/
//!   `sp`/`pc`, `halted`, `tick`, `gpio_out`, `gpio_oe`, and flag names.
//! - **Memory**: `memory_u8[addr]`, `memory_u16[addr]`, `memory_u32[addr]`,
//!   `memory_u64[addr]` where `addr` is any integer expression. Resolved
//!   by the context's [`AssertContext::lookup_memory`].
//! - **Operators**: `==`, `!=`, `<`, `<=`, `>`, `>=`, `+`, `-`, `*`, `/`,
//!   `&&`, `||`, `!`, `&`, `|`, `^`, `<<`, `>>`, unary `-`, unary `~`.
//!   Arithmetic wraps over `u64`; division by zero is an error.
//! - **Literals**: decimal (`42`), hex (`0xDEADBEEF`), binary (`0b1010`),
//!   underscores allowed (`1_000_000`), `true`, `false`.
//!
//! # Non-goals (deferred)
//!
//! - Loops, conditionals, bindings: the DSL is pure expression.
//! - Floating point, modulo.
//! - Memory slice comparison (`memory_u8[addr..len] == "DEAD"`).
//! - ELF symbol resolution (`symbol("name")`).
//! - Architecture-specific cycle counters (`cycles`).

use core::fmt;

pub mod evaluator;
pub mod lexer;
pub mod parser;

// ---------------------------------------------------------------------------
// AST
// ---------------------------------------------------------------------------

/// Assertion expression AST.
#[derive(Debug, Clone, PartialEq, Eq)]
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

impl MemWidth {
    /// Number of bytes this width reads.
    pub const fn byte_count(self) -> u32 {
        match self {
            MemWidth::U8 => 1,
            MemWidth::U16 => 2,
            MemWidth::U32 => 4,
            MemWidth::U64 => 8,
        }
    }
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
/// other SoC-specific names. SoC crates may expose their own adapters
/// for unit tests.
pub trait AssertContext {
    /// Look up a variable by name. Returns `None` if the name is not
    /// recognized by this context.
    fn lookup_var(&self, name: &str) -> Option<Value>;

    /// Look up memory at `addr` with the given width. Returns `None` if
    /// the address is unmapped or unreadable. `addr` is interpreted as
    /// an unsigned 64-bit byte address; implementations should truncate
    /// to the native pointer width of their architecture.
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

impl From<lexer::LexError> for AssertError {
    fn from(e: lexer::LexError) -> Self {
        AssertError::new(e.to_string())
    }
}

impl From<parser::ParseError> for AssertError {
    fn from(e: parser::ParseError) -> Self {
        AssertError::new(e.to_string())
    }
}

// ---------------------------------------------------------------------------
// Entry points
// ---------------------------------------------------------------------------

/// Parse an assertion expression from source text.
///
/// This is a thin wrapper over [`lexer::tokenize`] + [`parser::parse_tokens`].
/// For one-shot evaluation, see [`evaluator::parse_and_eval`].
pub fn parse(src: &str) -> Result<Expr, AssertError> {
    let tokens = lexer::tokenize(src)?;
    let expr = parser::parse_tokens(&tokens)?;
    Ok(expr)
}

/// Evaluate a pre-parsed expression against a context.
///
/// The `?Sized` bound lets callers pass either a concrete context
/// (`&MyCtx`) or a trait object (`&dyn AssertContext`).
pub fn eval<C: AssertContext + ?Sized>(expr: &Expr, ctx: &C) -> Result<Value, AssertError> {
    evaluator::eval_expr(expr, ctx)
}
