use crate::record::signal::{SignalKind, Value};
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VcdVar {
    pub id: String,
    pub scope: Vec<String>,
    pub name: String,
    pub width: u32,
}
impl VcdVar {
    pub fn canonical_signal(&self) -> Option<SignalKind> {
        let name = &self.name;
        let (base, suffix) = name.split_once('_').unwrap_or((name, ""));
        if let Some(pin) = base.strip_prefix("gpio").and_then(|n| n.parse::<u8>().ok()) {
            return match suffix {
                "" => Some(SignalKind::Pad(pin)),
                "out" => Some(SignalKind::Out(pin)),
                "oe" => Some(SignalKind::Oe(pin)),
                "in" => Some(SignalKind::In(pin)),
                _ => None,
            };
        }
        if let Some(port) = base.strip_prefix("uart").and_then(|n| n.parse::<u8>().ok()) {
            return match suffix {
                "tx" => Some(SignalKind::UartTx(port)),
                "rx" => Some(SignalKind::UartRx(port)),
                _ => None,
            };
        }
        None
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VcdChange {
    pub time: u64,
    pub var: usize,
    pub value: Value,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VcdCapture {
    pub timescale_fs: u128,
    pub vars: Vec<VcdVar>,
    pub changes: Vec<VcdChange>,
}
impl VcdCapture {
    pub fn parse_bytes(bytes: &[u8]) -> Result<Self, String> {
        Self::parse(&String::from_utf8_lossy(bytes))
    }
    pub fn parse(s: &str) -> Result<Self, String> {
        let mut positions = Vec::new();
        let mut offset = 0;
        for token in s.split_whitespace() {
            let at = offset + s[offset..].find(token).unwrap();
            positions.push((1 + s[..at].bytes().filter(|b| *b == b'\n').count(), token));
            offset = at + token.len();
        }
        let current = std::cell::Cell::new(0usize);
        let mut tokens = positions
            .iter()
            .enumerate()
            .map(|(i, (_, token))| {
                current.set(i);
                *token
            })
            .peekable();
        let parsed = (|| {
            let mut vars = Vec::new();
            let mut changes = Vec::new();
            let mut scope = Vec::new();
            let mut scale = None;
            let mut in_values = false;
            let mut time = 0u64;
            let mut off = false;
            while let Some(tok) = tokens.next() {
                if tok.starts_with('$') {
                    match tok {
                        "$timescale" => {
                            let n = tokens.next().ok_or("missing timescale")?;
                            let (num, unit) = if n.bytes().all(|b| b.is_ascii_digit()) {
                                (n, tokens.next().ok_or("missing timescale unit")?)
                            } else {
                                let pos = n
                                    .find(|c: char| !c.is_ascii_digit())
                                    .ok_or("invalid timescale")?;
                                n.split_at(pos)
                            };
                            let base = match unit {
                                "s" => 1_000_000_000_000_000u128,
                                "ms" => 1_000_000_000_000,
                                "us" => 1_000_000_000,
                                "ns" => 1_000_000,
                                "ps" => 1_000,
                                "fs" => 1,
                                _ => return Err("invalid timescale unit".into()),
                            };
                            scale = Some(
                                num.parse::<u128>()
                                    .map_err(|_| "invalid timescale")?
                                    .checked_mul(base)
                                    .ok_or("timescale overflow")?,
                            );
                            skip_end(&mut tokens)?
                        }
                        "$scope" => {
                            tokens.next().ok_or("missing scope type")?;
                            scope.push(tokens.next().ok_or("missing scope name")?.to_string());
                            skip_end(&mut tokens)?
                        }
                        "$upscope" => {
                            scope.pop().ok_or("unbalanced scope")?;
                            skip_end(&mut tokens)?
                        }
                        "$var" => {
                            tokens.next().ok_or("missing var type")?;
                            let width = tokens
                                .next()
                                .ok_or("missing width")?
                                .parse()
                                .map_err(|_| "invalid width")?;
                            let id = tokens.next().ok_or("missing id")?.to_string();
                            let name = tokens.next().ok_or("missing name")?.to_string();
                            skip_end(&mut tokens)?;
                            vars.push(VcdVar {
                                id,
                                scope: scope.clone(),
                                name,
                                width,
                            })
                        }
                        "$enddefinitions" => {
                            skip_end(&mut tokens)?;
                            in_values = true
                        }
                        "$dumpvars" | "$dumpall" | "$dumpon" => {}
                        "$dumpoff" => {
                            off = true;
                            for i in 0..vars.len() {
                                changes.push(VcdChange {
                                    time,
                                    var: i,
                                    value: Value::X,
                                })
                            }
                        }
                        "$end" => off = false,
                        _ => skip_end(&mut tokens)?,
                    }
                    continue;
                }
                if !in_values {
                    continue;
                }
                if let Some(n) = tok.strip_prefix('#') {
                    let next = n.parse::<u64>().map_err(|_| "invalid timestamp")?;
                    if next < time {
                        return Err("VCD timestamps decrease".into());
                    }
                    time = next;
                    continue;
                }
                let (value, id) = if let Some(bits) = tok.strip_prefix(['b', 'B']) {
                    let id = tokens.next().ok_or("missing vector id")?;
                    (
                        if bits.len() == 1 {
                            parse_value(bits.chars().next().unwrap())?
                        } else {
                            Value::X
                        },
                        id,
                    )
                } else if tok.starts_with(['r', 'R']) {
                    (Value::X, tokens.next().ok_or("missing real id")?)
                } else {
                    let mut chars = tok.chars();
                    let v = parse_value(chars.next().ok_or("empty change")?)?;
                    (v, chars.as_str())
                };
                let mut found = false;
                for (i, var) in vars.iter().enumerate() {
                    if var.id == id {
                        changes.push(VcdChange {
                            time,
                            var: i,
                            value: if off { Value::X } else { value },
                        });
                        found = true
                    }
                }
                if !found {
                    return Err(format!("unknown VCD id {id}"));
                }
            }
            Ok(Self {
                timescale_fs: scale.ok_or("missing timescale")?,
                vars,
                changes,
            })
        })();
        parsed.map_err(|error: String| {
            let (line, token) = positions
                .get(current.get())
                .copied()
                .unwrap_or((1, "<eof>"));
            format!("line {line} token {token:?}: {error}")
        })
    }
}
fn skip_end<'a>(tokens: &mut impl Iterator<Item = &'a str>) -> Result<(), String> {
    for t in tokens {
        if t == "$end" {
            return Ok(());
        }
        if t.starts_with('$') {
            return Err(format!("missing $end before {t}"));
        }
    }
    Err("missing $end".into())
}
fn parse_value(c: char) -> Result<Value, String> {
    match c {
        '0' | 'L' | 'l' => Ok(Value::V0),
        '1' | 'H' | 'h' => Ok(Value::V1),
        'x' | 'X' | 'U' | 'u' | 'W' | 'w' | '-' => Ok(Value::X),
        'z' | 'Z' => Ok(Value::Z),
        _ => Err("invalid VCD scalar".into()),
    }
}
#[cfg(test)]
mod round_trip_tests {
    use super::*;
    use crate::record::signal::SignalKind;
    use crate::record::vcd::writer::VcdWriter;
    #[test]
    fn writer_reader_round_trip() {
        let mut bytes = Vec::new();
        {
            let mut w = VcdWriter::new(
                &mut bytes,
                "test",
                125_000_000,
                &[SignalKind::Pad(0), SignalKind::In(0)],
                &[],
            )
            .unwrap();
            w.begin(&[Value::V0, Value::Z]).unwrap();
            w.change(5, 0, Value::V1).unwrap();
            w.change(5, 1, Value::V1).unwrap();
            w.finish(10).unwrap()
        }
        let c = VcdCapture::parse(std::str::from_utf8(&bytes).unwrap()).unwrap();
        assert_eq!(
            c.vars.iter().map(|v| v.name.as_str()).collect::<Vec<_>>(),
            vec!["gpio0", "gpio0_in"]
        );
        assert_eq!(
            c.changes
                .iter()
                .map(|v| (v.time, v.var, v.value))
                .collect::<Vec<_>>(),
            vec![
                (0, 0, Value::V0),
                (0, 1, Value::Z),
                (40, 0, Value::V1),
                (40, 1, Value::V1)
            ]
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sigrok_and_vectors() {
        let s = "$timescale 1 us $end\n$scope module libsigrok $end\n$var wire 1 ! D0 $end\n$var wire 8 \" bus [7:0] $end\n$upscope $end\n$enddefinitions $end\n#0\n$dumpvars\n0!\nb10101010 \"\n$end\n#2\n1!\n";
        let c = VcdCapture::parse(s).unwrap();
        assert_eq!(c.timescale_fs, 1_000_000_000);
        assert_eq!(c.vars.len(), 2);
        assert_eq!(c.changes.len(), 3);
    }
    #[test]
    fn malformed_vcd_errors_name_line_and_token() {
        let header = "$timescale 1 ns $end\n$scope module b $end\n$var wire 1 ! gpio0 $end\n$upscope $end $enddefinitions $end\n#5 0!\n";
        for (input, needle) in [
            (format!("{header}#4 1!"), "decrease"),
            (format!("{header}#6 1?"), "unknown VCD id"),
            (
                header.replace("$timescale 1 ns $end", ""),
                "missing timescale",
            ),
            (
                header.replace("$var wire 1 ! gpio0 $end", "$var wire 1 ! gpio0"),
                "missing $end",
            ),
        ] {
            let error = VcdCapture::parse(&input).unwrap_err();
            assert!(
                error.contains("line ") && error.contains("token ") && error.contains(needle),
                "{error}"
            );
        }
    }
    #[test]
    fn lossy_metadata_and_vhdl_scalars() {
        let vcd = b"$comment \xff $end $timescale 1 ns $end $scope module b $end $var wire 1 ! gpio0 $end $upscope $end $enddefinitions $end #0 $dumpvars H! $end #1 L! #2 U!";
        let parsed = VcdCapture::parse_bytes(vcd).unwrap();
        assert_eq!(
            parsed
                .changes
                .iter()
                .map(|change| change.value)
                .collect::<Vec<_>>(),
            vec![Value::V1, Value::V0, Value::X]
        );
    }
}
#[cfg(test)]
mod gtk_style_tests {
    use super::*;
    #[test]
    fn nested_scopes_vector_and_dumpoff() {
        let text = "$date omitted $end $timescale 10 ns $end \
            $scope module top $end $scope module gpio3 $end \
            $var wire 1 ! pad $end $var wire 1 ! pad_alias $end \
            $var wire 8 \" bus [7:0] $end \
            $upscope $end $upscope $end $enddefinitions $end \
            #0 $dumpvars 1! b10101010 \" $end \
            #5 $dumpoff $end #6 0!";
        let capture = VcdCapture::parse(text).unwrap();
        assert_eq!(capture.timescale_fs, 10_000_000);
        assert_eq!(capture.vars[0].scope, vec!["top", "gpio3"]);
        assert_eq!(capture.vars[2].width, 8);
        assert_eq!(
            capture
                .changes
                .iter()
                .filter(|c| c.time == 5 && c.value == Value::X)
                .count(),
            3
        );
        assert_eq!(
            capture
                .changes
                .iter()
                .filter(|c| c.time == 6 && c.value == Value::V0)
                .count(),
            2
        );
    }
}
