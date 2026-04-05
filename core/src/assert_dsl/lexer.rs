//! Lexer for the Layer 2 assertion expression DSL (Phase S-3).
//!
//! Tokenizes a Rust-like expression language used by `--assert <expr>`,
//! firmware fixture files, and (future) Phase G backends. See
//! [`super`] for the grammar and type rules.
//!
//! The lexer is hand-written, single-pass, and depends only on `core` /
//! `std`. It is intended to be invoked once per expression at startup
//! (not in any hot path), so simplicity is prioritized over throughput.

use core::fmt;

/// Token kinds recognized by the DSL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Token {
    /// Integer literal (already parsed into `u64`).
    Int(u64),
    /// `true` or `false`.
    Bool(bool),
    /// Identifier (variable name or reserved keyword like `memory_u32`).
    Ident(String),

    // Punctuation
    LParen,
    RParen,
    LBracket,
    RBracket,

    // Comparison
    EqEq,
    NotEq,
    Lt,
    Le,
    Gt,
    Ge,

    // Arithmetic
    Plus,
    Minus,
    Star,
    Slash,

    // Logical
    AndAnd,
    OrOr,
    Bang,

    // Bitwise
    Amp,
    Pipe,
    Caret,
    Tilde,
    Shl,
    Shr,

    /// End of input.
    Eof,
}

/// A token plus its byte span within the source text. The span is used
/// by the parser to produce diagnostics pointing at the offending
/// substring. Spans are byte offsets, not character offsets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpannedToken {
    pub token: Token,
    pub span: Span,
}

/// Half-open byte span `[start, end)` into the original source string.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

/// Lexer error (malformed literal, stray character, etc.).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LexError {
    pub message: String,
    pub span: Span,
}

impl fmt::Display for LexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "lex error at {}..{}: {}",
            self.span.start, self.span.end, self.message
        )
    }
}

/// Tokenize `src` into a list of [`SpannedToken`]s terminated by
/// [`Token::Eof`]. Whitespace is discarded; comments are not supported
/// (expressions are expected to be single-line).
pub fn tokenize(src: &str) -> Result<Vec<SpannedToken>, LexError> {
    let bytes = src.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0usize;

    while i < bytes.len() {
        let c = bytes[i];
        // Skip whitespace.
        if c == b' ' || c == b'\t' || c == b'\n' || c == b'\r' {
            i += 1;
            continue;
        }

        let start = i;
        let (tok, end) = match c {
            b'(' => (Token::LParen, i + 1),
            b')' => (Token::RParen, i + 1),
            b'[' => (Token::LBracket, i + 1),
            b']' => (Token::RBracket, i + 1),
            b'+' => (Token::Plus, i + 1),
            b'-' => (Token::Minus, i + 1),
            b'*' => (Token::Star, i + 1),
            b'/' => (Token::Slash, i + 1),
            b'^' => (Token::Caret, i + 1),
            b'~' => (Token::Tilde, i + 1),
            b'=' => {
                if bytes.get(i + 1) == Some(&b'=') {
                    (Token::EqEq, i + 2)
                } else {
                    return Err(LexError {
                        message: "unexpected '=', did you mean '=='?".to_string(),
                        span: Span {
                            start: i,
                            end: i + 1,
                        },
                    });
                }
            }
            b'!' => {
                if bytes.get(i + 1) == Some(&b'=') {
                    (Token::NotEq, i + 2)
                } else {
                    (Token::Bang, i + 1)
                }
            }
            b'<' => match bytes.get(i + 1) {
                Some(&b'=') => (Token::Le, i + 2),
                Some(&b'<') => (Token::Shl, i + 2),
                _ => (Token::Lt, i + 1),
            },
            b'>' => match bytes.get(i + 1) {
                Some(&b'=') => (Token::Ge, i + 2),
                Some(&b'>') => (Token::Shr, i + 2),
                _ => (Token::Gt, i + 1),
            },
            b'&' => {
                if bytes.get(i + 1) == Some(&b'&') {
                    (Token::AndAnd, i + 2)
                } else {
                    (Token::Amp, i + 1)
                }
            }
            b'|' => {
                if bytes.get(i + 1) == Some(&b'|') {
                    (Token::OrOr, i + 2)
                } else {
                    (Token::Pipe, i + 1)
                }
            }
            b'0'..=b'9' => {
                let (value, end) = lex_int(bytes, i)?;
                (Token::Int(value), end)
            }
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                let end = lex_ident_end(bytes, i);
                let ident = &src[i..end];
                let tok = match ident {
                    "true" => Token::Bool(true),
                    "false" => Token::Bool(false),
                    _ => Token::Ident(ident.to_string()),
                };
                (tok, end)
            }
            _ => {
                return Err(LexError {
                    message: format!("unexpected character {:?}", c as char),
                    span: Span {
                        start: i,
                        end: i + 1,
                    },
                });
            }
        };

        tokens.push(SpannedToken {
            token: tok,
            span: Span { start, end },
        });
        i = end;
    }

    tokens.push(SpannedToken {
        token: Token::Eof,
        span: Span {
            start: bytes.len(),
            end: bytes.len(),
        },
    });
    Ok(tokens)
}

/// Lex an integer literal starting at `i`. Supports decimal (no prefix),
/// hex (`0x` / `0X`), and binary (`0b` / `0B`). Underscores are allowed
/// between digits and are stripped before parsing. Returns `(value, end)`.
fn lex_int(bytes: &[u8], i: usize) -> Result<(u64, usize), LexError> {
    let start = i;
    let mut j = i;

    // Detect radix prefix.
    let (radix, mut j_digits_start) = if bytes[j] == b'0' && j + 1 < bytes.len() {
        match bytes[j + 1] {
            b'x' | b'X' => (16u32, j + 2),
            b'b' | b'B' => (2u32, j + 2),
            _ => (10u32, j),
        }
    } else {
        (10u32, j)
    };
    j = j_digits_start;

    let digits_start = j;
    while j < bytes.len() {
        let c = bytes[j];
        let ok = match radix {
            10 => c.is_ascii_digit() || c == b'_',
            16 => c.is_ascii_hexdigit() || c == b'_',
            2 => c == b'0' || c == b'1' || c == b'_',
            _ => unreachable!(),
        };
        if !ok {
            break;
        }
        j += 1;
    }

    if j == digits_start {
        return Err(LexError {
            message: format!("malformed integer literal (radix {})", radix),
            span: Span { start, end: j },
        });
    }

    // Strip underscores, then parse.
    let raw = &bytes[digits_start..j];
    let mut buf = String::with_capacity(raw.len());
    for &b in raw {
        if b != b'_' {
            buf.push(b as char);
        }
    }
    if buf.is_empty() {
        return Err(LexError {
            message: "integer literal contains only underscores".to_string(),
            span: Span { start, end: j },
        });
    }
    let value = u64::from_str_radix(&buf, radix).map_err(|e| LexError {
        message: format!("invalid integer literal: {}", e),
        span: Span { start, end: j },
    })?;

    // Silence unused-assignment lint for the radix-prefix tracker.
    let _ = &mut j_digits_start;

    Ok((value, j))
}

/// Return the byte index just past the last identifier character
/// starting at `i`. The caller has already verified `bytes[i]` is a
/// valid identifier start.
fn lex_ident_end(bytes: &[u8], i: usize) -> usize {
    let mut j = i + 1;
    while j < bytes.len() {
        let c = bytes[j];
        if c.is_ascii_alphanumeric() || c == b'_' {
            j += 1;
        } else {
            break;
        }
    }
    j
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(src: &str) -> Vec<Token> {
        tokenize(src)
            .unwrap()
            .into_iter()
            .map(|t| t.token)
            .collect()
    }

    #[test]
    fn empty_input_produces_only_eof() {
        assert_eq!(kinds(""), vec![Token::Eof]);
        assert_eq!(kinds("   \t\n"), vec![Token::Eof]);
    }

    #[test]
    fn integer_literals_decimal_hex_binary() {
        assert_eq!(kinds("42"), vec![Token::Int(42), Token::Eof]);
        assert_eq!(
            kinds("0xDEADBEEF"),
            vec![Token::Int(0xDEAD_BEEF), Token::Eof]
        );
        assert_eq!(kinds("0b1010"), vec![Token::Int(0b1010), Token::Eof]);
        assert_eq!(
            kinds("0xDEAD_BEEF"),
            vec![Token::Int(0xDEAD_BEEF), Token::Eof]
        );
        assert_eq!(kinds("1_000_000"), vec![Token::Int(1_000_000), Token::Eof]);
    }

    #[test]
    fn identifiers_and_booleans() {
        assert_eq!(
            kinds("r0 pc halted true false memory_u32"),
            vec![
                Token::Ident("r0".to_string()),
                Token::Ident("pc".to_string()),
                Token::Ident("halted".to_string()),
                Token::Bool(true),
                Token::Bool(false),
                Token::Ident("memory_u32".to_string()),
                Token::Eof,
            ]
        );
    }

    #[test]
    fn compound_operators() {
        assert_eq!(
            kinds("== != <= >= << >> && ||"),
            vec![
                Token::EqEq,
                Token::NotEq,
                Token::Le,
                Token::Ge,
                Token::Shl,
                Token::Shr,
                Token::AndAnd,
                Token::OrOr,
                Token::Eof,
            ]
        );
    }

    #[test]
    fn single_char_operators() {
        assert_eq!(
            kinds("+ - * / ! ~ & | ^ < >"),
            vec![
                Token::Plus,
                Token::Minus,
                Token::Star,
                Token::Slash,
                Token::Bang,
                Token::Tilde,
                Token::Amp,
                Token::Pipe,
                Token::Caret,
                Token::Lt,
                Token::Gt,
                Token::Eof,
            ]
        );
    }

    #[test]
    fn punctuation() {
        assert_eq!(
            kinds("( ) [ ]"),
            vec![
                Token::LParen,
                Token::RParen,
                Token::LBracket,
                Token::RBracket,
                Token::Eof,
            ]
        );
    }

    #[test]
    fn realistic_expression() {
        assert_eq!(
            kinds("r0 == 42 && memory_u32[0x20010000] == 0xDEADBEEF && !halted"),
            vec![
                Token::Ident("r0".to_string()),
                Token::EqEq,
                Token::Int(42),
                Token::AndAnd,
                Token::Ident("memory_u32".to_string()),
                Token::LBracket,
                Token::Int(0x2001_0000),
                Token::RBracket,
                Token::EqEq,
                Token::Int(0xDEAD_BEEF),
                Token::AndAnd,
                Token::Bang,
                Token::Ident("halted".to_string()),
                Token::Eof,
            ]
        );
    }

    #[test]
    fn stray_character_is_error() {
        let err = tokenize("r0 @ 1").unwrap_err();
        assert!(err.message.contains("unexpected character"));
        assert_eq!(err.span.start, 3);
    }

    #[test]
    fn lone_equals_is_error() {
        let err = tokenize("r0 = 1").unwrap_err();
        assert!(err.message.contains("'=='"));
    }

    #[test]
    fn empty_hex_literal_is_error() {
        let err = tokenize("0x").unwrap_err();
        assert!(err.message.contains("malformed integer"));
    }

    #[test]
    fn spans_point_to_source() {
        let toks = tokenize("r0 == 42").unwrap();
        assert_eq!(toks[0].span, Span { start: 0, end: 2 });
        assert_eq!(toks[1].span, Span { start: 3, end: 5 });
        assert_eq!(toks[2].span, Span { start: 6, end: 8 });
    }
}
