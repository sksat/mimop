//! Callgrind's aggregate event counter.
/// Parse the aggregate Ir count from a Callgrind output file.
pub fn parse_ir(input: &str) -> Result<u64, String> {
    let events = input
        .lines()
        .find_map(|line| line.strip_prefix("events:"))
        .ok_or("missing events: line")?;
    let index = events
        .split_whitespace()
        .position(|event| event == "Ir")
        .ok_or("missing Ir event")?;
    let values = input
        .lines()
        .find_map(|line| line.strip_prefix("summary:"))
        .or_else(|| input.lines().find_map(|line| line.strip_prefix("totals:")))
        .ok_or("missing summary: or totals: line")?;
    let value = values
        .split_whitespace()
        .nth(index)
        .ok_or("missing Ir column")?;
    let ir = value
        .parse::<u64>()
        .map_err(|_| format!("non-numeric Ir: {value}"))?;
    if ir == 0 {
        return Err(
            "zero Ir: check essiun_icount_measured symbol, profiling symbols and strip setting"
                .into(),
        );
    }
    Ok(ir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_real_callgrind_322_header() {
        let output = "# callgrind format
version: 1
creator: callgrind-3.22.0
pid: 7
cmd:  /w/target/profiling/essiun-icount run --workload rp2350/blink_sio/run_until --fw-dir /fw
part: 1


desc: I1 cache: 
desc: D1 cache: 
desc: LL cache: 

desc: Timerange: Basic block 0 - 61234567
desc: Trigger: Program termination

positions: line
events: Ir
summary: 199275959


ob=(1) /w/target/profiling/essiun-icount
fl=(1) ???
fn=(1) essiun_icount_measured
0 12

totals: 199275959
";
        assert_eq!(parse_ir(output), Ok(199_275_959));
    }
    #[test]
    fn parse_columns_and_fallback() {
        assert_eq!(parse_ir("events: Dr Ir Dw\nsummary: 2 42 3"), Ok(42));
        assert_eq!(parse_ir("events: Ir\ntotals: 7"), Ok(7));
    }
    #[test]
    fn errors() {
        for (s, message) in [
            ("", "events"),
            ("events: Dr\nsummary: 1", "Ir event"),
            ("events: Ir", "summary"),
            ("events: Ir\nsummary: abc", "non-numeric"),
            ("events: Ir\nsummary: 0", "symbol"),
        ] {
            assert!(parse_ir(s).unwrap_err().contains(message));
        }
    }
}
