//! Recursive-descent parser for the Layer 2 assertion expression DSL
//! (Phase S-3).
//!
//! Consumes tokens produced by [`super::lexer`] and produces an
//! [`Expr`](crate::assert_dsl::Expr) AST. The grammar and precedence
//! ladder are documented on the module ([`super`]). Parsing is a single
//! left-to-right pass; errors point at the offending span.

use crate::assert_dsl::lexer::{Span, SpannedToken, Token};
use crate::assert_dsl::{BinOp, Expr, MemWidth, UnOp};

use core::fmt;

/// Parse error with an optional span into the original source text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    pub message: String,
    pub span: Span,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "parse error at {}..{}: {}",
            self.span.start, self.span.end, self.message
        )
    }
}

/// Parse a token stream into a top-level [`Expr`]. The stream must end
/// with [`Token::Eof`].
pub fn parse_tokens(tokens: &[SpannedToken]) -> Result<Expr, ParseError> {
    let mut p = Parser::new(tokens);
    let expr = p.parse_or()?;
    if !matches!(p.peek().token, Token::Eof) {
        return Err(ParseError {
            message: format!("unexpected trailing token: {:?}", p.peek().token),
            span: p.peek().span,
        });
    }
    Ok(expr)
}

struct Parser<'a> {
    tokens: &'a [SpannedToken],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn new(tokens: &'a [SpannedToken]) -> Self {
        Self { tokens, pos: 0 }
    }

    fn peek(&self) -> &SpannedToken {
        &self.tokens[self.pos]
    }

    fn advance(&mut self) -> &SpannedToken {
        let t = &self.tokens[self.pos];
        if !matches!(t.token, Token::Eof) {
            self.pos += 1;
        }
        t
    }

    /// If the current token matches one of `kinds`, advance past it and
    /// return the matched kind. Returns `None` if no match.
    fn eat_any(&mut self, kinds: &[Token]) -> Option<Token> {
        let cur = &self.tokens[self.pos].token;
        for k in kinds {
            if discriminant_eq(cur, k) {
                let tok = cur.clone();
                self.pos += 1;
                return Some(tok);
            }
        }
        None
    }

    // ---- expression levels (low precedence first) ----

    fn parse_or(&mut self) -> Result<Expr, ParseError> {
        let mut lhs = self.parse_and()?;
        while self.eat_any(&[Token::OrOr]).is_some() {
            let rhs = self.parse_and()?;
            lhs = Expr::Binary {
                op: BinOp::Or,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
            };
        }
        Ok(lhs)
    }

    fn parse_and(&mut self) -> Result<Expr, ParseError> {
        let mut lhs = self.parse_eq()?;
        while self.eat_any(&[Token::AndAnd]).is_some() {
            let rhs = self.parse_eq()?;
            lhs = Expr::Binary {
                op: BinOp::And,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
            };
        }
        Ok(lhs)
    }

    fn parse_eq(&mut self) -> Result<Expr, ParseError> {
        let mut lhs = self.parse_rel()?;
        while let Some(tok) = self.eat_any(&[Token::EqEq, Token::NotEq]) {
            let op = match tok {
                Token::EqEq => BinOp::Eq,
                Token::NotEq => BinOp::Ne,
                _ => unreachable!(),
            };
            let rhs = self.parse_rel()?;
            lhs = Expr::Binary {
                op,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
            };
        }
        Ok(lhs)
    }

    fn parse_rel(&mut self) -> Result<Expr, ParseError> {
        let mut lhs = self.parse_bitor()?;
        while let Some(tok) = self.eat_any(&[Token::Lt, Token::Le, Token::Gt, Token::Ge]) {
            let op = match tok {
                Token::Lt => BinOp::Lt,
                Token::Le => BinOp::Le,
                Token::Gt => BinOp::Gt,
                Token::Ge => BinOp::Ge,
                _ => unreachable!(),
            };
            let rhs = self.parse_bitor()?;
            lhs = Expr::Binary {
                op,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
            };
        }
        Ok(lhs)
    }

    fn parse_bitor(&mut self) -> Result<Expr, ParseError> {
        let mut lhs = self.parse_bitxor()?;
        while self.eat_any(&[Token::Pipe]).is_some() {
            let rhs = self.parse_bitxor()?;
            lhs = Expr::Binary {
                op: BinOp::BitOr,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
            };
        }
        Ok(lhs)
    }

    fn parse_bitxor(&mut self) -> Result<Expr, ParseError> {
        let mut lhs = self.parse_bitand()?;
        while self.eat_any(&[Token::Caret]).is_some() {
            let rhs = self.parse_bitand()?;
            lhs = Expr::Binary {
                op: BinOp::BitXor,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
            };
        }
        Ok(lhs)
    }

    fn parse_bitand(&mut self) -> Result<Expr, ParseError> {
        let mut lhs = self.parse_shift()?;
        while self.eat_any(&[Token::Amp]).is_some() {
            let rhs = self.parse_shift()?;
            lhs = Expr::Binary {
                op: BinOp::BitAnd,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
            };
        }
        Ok(lhs)
    }

    fn parse_shift(&mut self) -> Result<Expr, ParseError> {
        let mut lhs = self.parse_add()?;
        while let Some(tok) = self.eat_any(&[Token::Shl, Token::Shr]) {
            let op = match tok {
                Token::Shl => BinOp::Shl,
                Token::Shr => BinOp::Shr,
                _ => unreachable!(),
            };
            let rhs = self.parse_add()?;
            lhs = Expr::Binary {
                op,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
            };
        }
        Ok(lhs)
    }

    fn parse_add(&mut self) -> Result<Expr, ParseError> {
        let mut lhs = self.parse_mul()?;
        while let Some(tok) = self.eat_any(&[Token::Plus, Token::Minus]) {
            let op = match tok {
                Token::Plus => BinOp::Add,
                Token::Minus => BinOp::Sub,
                _ => unreachable!(),
            };
            let rhs = self.parse_mul()?;
            lhs = Expr::Binary {
                op,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
            };
        }
        Ok(lhs)
    }

    fn parse_mul(&mut self) -> Result<Expr, ParseError> {
        let mut lhs = self.parse_unary()?;
        while let Some(tok) = self.eat_any(&[Token::Star, Token::Slash]) {
            let op = match tok {
                Token::Star => BinOp::Mul,
                Token::Slash => BinOp::Div,
                _ => unreachable!(),
            };
            let rhs = self.parse_unary()?;
            lhs = Expr::Binary {
                op,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
            };
        }
        Ok(lhs)
    }

    fn parse_unary(&mut self) -> Result<Expr, ParseError> {
        if let Some(tok) = self.eat_any(&[Token::Bang, Token::Minus, Token::Tilde]) {
            let op = match tok {
                Token::Bang => UnOp::Not,
                Token::Minus => UnOp::Neg,
                Token::Tilde => UnOp::BitNot,
                _ => unreachable!(),
            };
            let rhs = self.parse_unary()?;
            return Ok(Expr::Unary {
                op,
                rhs: Box::new(rhs),
            });
        }
        self.parse_primary()
    }

    fn parse_primary(&mut self) -> Result<Expr, ParseError> {
        let cur = self.peek().clone();
        match cur.token {
            Token::Int(v) => {
                self.advance();
                Ok(Expr::Int(v))
            }
            Token::Bool(b) => {
                self.advance();
                Ok(Expr::Bool(b))
            }
            Token::LParen => {
                self.advance();
                let inner = self.parse_or()?;
                let close = self.advance();
                if !matches!(close.token, Token::RParen) {
                    return Err(ParseError {
                        message: format!("expected ')', found {:?}", close.token),
                        span: close.span,
                    });
                }
                Ok(inner)
            }
            Token::Ident(name) => {
                self.advance();
                // Memory access: memory_u{8,16,32,64}[addr]
                if let Some(width) = memory_width_from_name(&name)
                    && matches!(self.peek().token, Token::LBracket)
                {
                    self.advance(); // consume '['
                    let addr = self.parse_or()?;
                    let close = self.advance();
                    if !matches!(close.token, Token::RBracket) {
                        return Err(ParseError {
                            message: format!("expected ']', found {:?}", close.token),
                            span: close.span,
                        });
                    }
                    return Ok(Expr::MemoryAccess {
                        width,
                        addr: Box::new(addr),
                    });
                }
                Ok(Expr::Var(name))
            }
            other => Err(ParseError {
                message: format!("unexpected token {:?} in primary expression", other),
                span: cur.span,
            }),
        }
    }
}

/// If `name` is `memory_u8` / `memory_u16` / `memory_u32` / `memory_u64`
/// return the corresponding [`MemWidth`], else `None`.
fn memory_width_from_name(name: &str) -> Option<MemWidth> {
    match name {
        "memory_u8" => Some(MemWidth::U8),
        "memory_u16" => Some(MemWidth::U16),
        "memory_u32" => Some(MemWidth::U32),
        "memory_u64" => Some(MemWidth::U64),
        _ => None,
    }
}

/// Compare two `Token` values ignoring any payload. We need this because
/// `Token::Int(_)` and `Token::Ident(_)` carry values — matching by
/// discriminant alone suffices for the operator-only lookahead used in
/// [`Parser::eat_any`].
fn discriminant_eq(a: &Token, b: &Token) -> bool {
    core::mem::discriminant(a) == core::mem::discriminant(b)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assert_dsl::lexer::tokenize;

    fn parse(src: &str) -> Expr {
        parse_tokens(&tokenize(src).unwrap()).unwrap()
    }

    fn parse_err(src: &str) -> String {
        match parse_tokens(&tokenize(src).unwrap()) {
            Err(e) => e.message,
            Ok(expr) => panic!("expected parse error, got {:?}", expr),
        }
    }

    #[test]
    fn literal_and_var() {
        assert!(matches!(parse("42"), Expr::Int(42)));
        assert!(matches!(parse("true"), Expr::Bool(true)));
        match parse("r0") {
            Expr::Var(name) => assert_eq!(name, "r0"),
            other => panic!("expected Var(r0), got {:?}", other),
        }
    }

    #[test]
    fn unary_chain() {
        let e = parse("!!true");
        // Expected: Unary(Not, Unary(Not, Bool(true)))
        match e {
            Expr::Unary { op: UnOp::Not, rhs } => match *rhs {
                Expr::Unary { op: UnOp::Not, rhs } => assert!(matches!(*rhs, Expr::Bool(true))),
                other => panic!("inner: {:?}", other),
            },
            other => panic!("outer: {:?}", other),
        }
    }

    #[test]
    fn precedence_and_over_or() {
        // a || b && c  parses as  a || (b && c)
        let e = parse("false || true && false");
        match e {
            Expr::Binary {
                op: BinOp::Or,
                lhs,
                rhs,
            } => {
                assert!(matches!(*lhs, Expr::Bool(false)));
                assert!(matches!(*rhs, Expr::Binary { op: BinOp::And, .. }));
            }
            other => panic!("{:?}", other),
        }
    }

    #[test]
    fn precedence_eq_over_and() {
        // r0 == 1 && r1 == 2  parses as  (r0 == 1) && (r1 == 2)
        let e = parse("r0 == 1 && r1 == 2");
        match e {
            Expr::Binary {
                op: BinOp::And,
                lhs,
                rhs,
            } => {
                assert!(matches!(*lhs, Expr::Binary { op: BinOp::Eq, .. }));
                assert!(matches!(*rhs, Expr::Binary { op: BinOp::Eq, .. }));
            }
            other => panic!("{:?}", other),
        }
    }

    #[test]
    fn precedence_shift_over_compare() {
        // a < b << c  parses as  a < (b << c)
        let e = parse("1 < 2 << 3");
        match e {
            Expr::Binary {
                op: BinOp::Lt,
                lhs,
                rhs,
            } => {
                assert!(matches!(*lhs, Expr::Int(1)));
                assert!(matches!(*rhs, Expr::Binary { op: BinOp::Shl, .. }));
            }
            other => panic!("{:?}", other),
        }
    }

    #[test]
    fn precedence_mul_over_add() {
        // 1 + 2 * 3 parses as 1 + (2 * 3)
        let e = parse("1 + 2 * 3");
        match e {
            Expr::Binary {
                op: BinOp::Add,
                lhs,
                rhs,
            } => {
                assert!(matches!(*lhs, Expr::Int(1)));
                assert!(matches!(*rhs, Expr::Binary { op: BinOp::Mul, .. }));
            }
            other => panic!("{:?}", other),
        }
    }

    #[test]
    fn bitwise_precedence_ladder() {
        // Verify: & > ^ > | > shift > mul > add
        // a | b & c parses as a | (b & c)
        let e = parse("1 | 2 & 3");
        match e {
            Expr::Binary {
                op: BinOp::BitOr,
                lhs,
                rhs,
            } => {
                assert!(matches!(*lhs, Expr::Int(1)));
                assert!(matches!(
                    *rhs,
                    Expr::Binary {
                        op: BinOp::BitAnd,
                        ..
                    }
                ));
            }
            other => panic!("{:?}", other),
        }
        // a ^ b | c parses as (a ^ b) ... wait, | is higher than ^ in our ladder?
        // Our ladder (low to high): || && == <> | ^ & << + * unary
        // So ^ binds tighter than |: a | b ^ c -> a | (b ^ c)
        let e = parse("1 | 2 ^ 3");
        match e {
            Expr::Binary {
                op: BinOp::BitOr,
                lhs,
                rhs,
            } => {
                assert!(matches!(*lhs, Expr::Int(1)));
                assert!(matches!(
                    *rhs,
                    Expr::Binary {
                        op: BinOp::BitXor,
                        ..
                    }
                ));
            }
            other => panic!("{:?}", other),
        }
    }

    #[test]
    fn parentheses_override_precedence() {
        // (1 + 2) * 3 → Mul(Add(1,2), 3)
        let e = parse("(1 + 2) * 3");
        match e {
            Expr::Binary {
                op: BinOp::Mul,
                lhs,
                rhs,
            } => {
                assert!(matches!(*lhs, Expr::Binary { op: BinOp::Add, .. }));
                assert!(matches!(*rhs, Expr::Int(3)));
            }
            other => panic!("{:?}", other),
        }
    }

    #[test]
    fn left_associativity() {
        // 1 - 2 - 3 → (1 - 2) - 3
        let e = parse("1 - 2 - 3");
        match e {
            Expr::Binary {
                op: BinOp::Sub,
                lhs,
                rhs,
            } => {
                assert!(matches!(*lhs, Expr::Binary { op: BinOp::Sub, .. }));
                assert!(matches!(*rhs, Expr::Int(3)));
            }
            other => panic!("{:?}", other),
        }
    }

    #[test]
    fn memory_access_parses() {
        let e = parse("memory_u32[0x20010000]");
        match e {
            Expr::MemoryAccess { width, addr } => {
                assert_eq!(width, MemWidth::U32);
                assert!(matches!(*addr, Expr::Int(0x2001_0000)));
            }
            other => panic!("{:?}", other),
        }
    }

    #[test]
    fn memory_access_with_expr_address() {
        let e = parse("memory_u8[r0 + 4]");
        match e {
            Expr::MemoryAccess { width, addr } => {
                assert_eq!(width, MemWidth::U8);
                assert!(matches!(*addr, Expr::Binary { op: BinOp::Add, .. }));
            }
            other => panic!("{:?}", other),
        }
    }

    #[test]
    fn realistic_assertion() {
        // r0 == 42 && memory_u32[0x20010000] == 0xDEADBEEF && !halted
        let e = parse("r0 == 42 && memory_u32[0x20010000] == 0xDEADBEEF && !halted");
        // Top-level should be Binary(And, Binary(And, ..., ...), Unary(Not, Var(halted)))
        match e {
            Expr::Binary {
                op: BinOp::And,
                lhs: _lhs,
                rhs,
            } => {
                assert!(matches!(*rhs, Expr::Unary { op: UnOp::Not, .. }));
            }
            other => panic!("{:?}", other),
        }
    }

    #[test]
    fn unmatched_paren_errors() {
        let msg = parse_err("(1 + 2");
        assert!(msg.contains("expected ')'"));
    }

    #[test]
    fn unmatched_bracket_errors() {
        let msg = parse_err("memory_u32[1 + 2");
        assert!(msg.contains("expected ']'"));
    }

    #[test]
    fn trailing_garbage_errors() {
        let msg = parse_err("r0 1");
        assert!(msg.contains("trailing"));
    }

    #[test]
    fn memory_access_rejects_unknown_width() {
        // memory_u7 is not a recognized keyword, so it parses as Var,
        // but then the following [ is unexpected — we'll get a parse
        // error on the trailing bracket.
        let toks = tokenize("memory_u7[0]").unwrap();
        let err = parse_tokens(&toks).unwrap_err();
        assert!(err.message.contains("trailing"));
    }
}
