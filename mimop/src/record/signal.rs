#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Value {
    V0,
    V1,
    X,
    Z,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SignalKind {
    Pad(u8),
    Out(u8),
    Oe(u8),
    In(u8),
    UartTx(u8),
    UartRx(u8),
}
impl SignalKind {
    pub fn canonical(self) -> String {
        match self {
            Self::Pad(p) => format!("gpio{p}"),
            Self::Out(p) => format!("gpio{p}.out"),
            Self::Oe(p) => format!("gpio{p}.oe"),
            Self::In(p) => format!("gpio{p}.in"),
            Self::UartTx(p) => format!("uart{p}.tx"),
            Self::UartRx(p) => format!("uart{p}.rx"),
        }
    }
}
fn matches_glob(pattern: &str, name: &str) -> bool {
    let mut remaining = name;
    let parts: Vec<_> = pattern.split('*').collect();
    if parts.len() == 1 {
        return pattern == name;
    }
    if !remaining.starts_with(parts[0]) {
        return false;
    }
    remaining = &remaining[parts[0].len()..];
    for (i, part) in parts.iter().enumerate().skip(1) {
        if part.is_empty() {
            continue;
        }
        if let Some(pos) = remaining.find(part) {
            if i == parts.len() - 1 && pos + part.len() != remaining.len() {
                return false;
            }
            remaining = &remaining[pos + part.len()..];
        } else {
            return false;
        }
    }
    true
}
pub fn select(selection: Option<&str>, pins: u8, ports: u8) -> Result<Vec<SignalKind>, String> {
    let all = || {
        let mut v = Vec::new();
        for p in 0..pins {
            v.extend([
                SignalKind::Pad(p),
                SignalKind::Out(p),
                SignalKind::Oe(p),
                SignalKind::In(p),
            ]);
        }
        for p in 0..ports {
            v.extend([SignalKind::UartTx(p), SignalKind::UartRx(p)]);
        }
        v
    };
    if selection.is_none() {
        let mut v = (0..pins).map(SignalKind::Pad).collect::<Vec<_>>();
        for p in 0..ports {
            v.extend([SignalKind::UartTx(p), SignalKind::UartRx(p)]);
        }
        return Ok(v);
    }
    let mut result = Vec::new();
    for raw in selection.unwrap().split(',') {
        let pattern = raw.trim();
        let expanded = if let Some((a, b)) = pattern.split_once("..") {
            let digits = a.trim_start_matches(|c: char| !c.is_ascii_digit());
            let start: usize = digits
                .parse()
                .map_err(|_| format!("invalid range {pattern}"))?;
            let end_digits = b.trim_end_matches(|c: char| !c.is_ascii_digit());
            let suffix = &b[end_digits.len()..];
            let end: usize = end_digits
                .parse()
                .map_err(|_| format!("invalid range {pattern}"))?;
            if end < start || end - start > 255 {
                return Err(format!("invalid range {pattern}"));
            }
            let prefix = &a[..a.len() - digits.len()];
            (start..=end)
                .map(|n| format!("{prefix}{n}{suffix}"))
                .collect::<Vec<_>>()
        } else {
            vec![pattern.to_string()]
        };
        let mut matched = false;
        for pat in expanded {
            for kind in all() {
                if matches_glob(&pat, &kind.canonical()) {
                    matched = true;
                    if !result.contains(&kind) {
                        result.push(kind)
                    }
                }
            }
        }
        if !matched {
            return Err(format!("signal pattern matched nothing: {pattern}"));
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selection_order_and_dedup() {
        assert_eq!(
            select(Some("gpio0..2.in"), 3, 0).unwrap(),
            vec![SignalKind::In(0), SignalKind::In(1), SignalKind::In(2)]
        );
        assert_eq!(
            select(Some("gpio2,gpio0..2,gpio*.oe,uart0.*"), 3, 1).unwrap(),
            vec![
                SignalKind::Pad(2),
                SignalKind::Pad(0),
                SignalKind::Pad(1),
                SignalKind::Oe(0),
                SignalKind::Oe(1),
                SignalKind::Oe(2),
                SignalKind::UartTx(0),
                SignalKind::UartRx(0)
            ]
        );
        assert!(select(Some("gpio99"), 3, 1).is_err());
    }
}
