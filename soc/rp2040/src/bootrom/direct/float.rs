//! RP2040 §2.8.3.2. Apply the ROM's non-IEEE boundary rules in the operand precision.
fn pair(r: &[u32]) -> u64 {
    u64::from(r[0]) | u64::from(r[1]) << 32
}

fn wide(r: &mut [u32], bits: u64) {
    r[0] = bits as u32;
    r[1] = (bits >> 32) as u32;
}

macro_rules! precision {
    ($name:ident, $f:ty, $words:expr, $other:ty) => {
        pub(super) fn $name(r: &mut [u32], slot: u32, version: u8) -> Result<(), String> {
            fn normalize(x: $f) -> $f {
                if x.is_subnormal() {
                    (0.0 as $f).copysign(x)
                } else if x.is_nan() {
                    <$f>::INFINITY.copysign(x)
                } else {
                    x
                }
            }
            fn put(r: &mut [u32], x: $f) {
                let bits = normalize(x).to_bits();
                if $words == 1 {
                    r[0] = bits as u32;
                } else {
                    wide(r, bits as u64);
                }
            }
            let a = normalize(<$f>::from_bits(pair(r) as _));
            let b = normalize(<$f>::from_bits(pair(&r[$words..]) as _));
            if (15..=18).contains(&slot) && a.abs() >= if $words == 1 { 128.0 } else { 1024.0 } {
                return Err("RP2040 boot ROM: angle outside trigonometric range".into());
            }
            let value = match slot {
                0 => a + b,
                1 => a - b,
                2 => a * b,
                3 => a / b,
                6 if a < 0.0 => {
                    if version == 1 {
                        <$f>::INFINITY
                    } else {
                        <$f>::NEG_INFINITY
                    }
                }
                6 => a.sqrt(),
                7..=10 | 27..=30 => {
                    let n = if slot % 2 == 0 { r[$words] as i32 } else { 0 };
                    let scaled = if a == 0.0 || a.is_infinite() {
                        a as f64
                    } else {
                        let mut v = a as f64;
                        let mut shift = n.clamp(-2200, 2200);
                        while shift != 0 {
                            let step = shift.clamp(-512, 512);
                            v *= 2f64.powi(step);
                            shift -= step;
                        }
                        v
                    };
                    let v = if a < 0.0 && scaled == 0.0 {
                        -1.0
                    } else {
                        scaled.floor()
                    };
                    match slot {
                        7 | 8 => r[0] = v as i32 as u32,
                        9 | 10 => r[0] = v as u32,
                        27 | 28 => wide(r, v as i64 as u64),
                        _ => wide(r, v as u64),
                    }
                    return Ok(());
                }
                11..=14 | 23..=26 => {
                    let v = match slot {
                        11 | 12 => r[0] as i32 as $f,
                        13 | 14 => r[0] as $f,
                        23 | 24 => pair(r) as i64 as $f,
                        _ => pair(r) as $f,
                    };
                    let n = if slot % 2 == 0 {
                        r[if slot < 23 { 1 } else { 2 }] as i32
                    } else {
                        0
                    };
                    let mut shift = -n.clamp(-1200, 1200);
                    let mut scaled = v;
                    while shift != 0 {
                        let step = shift.clamp(-64, 64);
                        scaled *= (2.0 as $f).powi(step);
                        shift -= step;
                    }
                    scaled
                }
                15 => a.cos(),
                16 => a.sin(),
                17 => a.tan(),
                18 if version == 3 => {
                    let (sin, cos) = a.sin_cos();
                    put(&mut r[$words..], cos);
                    sin
                }
                19 => a.exp(),
                20 if a <= 0.0 => <$f>::NEG_INFINITY,
                20 => a.ln(),
                21 => {
                    r[0] = a.partial_cmp(&b).unwrap() as i32 as u32;
                    return Ok(());
                }
                22 => a.atan2(b),
                31 => {
                    let x = a as $other;
                    let bits = if x.is_subnormal() {
                        (0.0 as $other).copysign(x)
                    } else {
                        x
                    }
                    .to_bits();
                    if $words == 1 {
                        wide(r, bits as u64);
                    } else {
                        r[0] = bits as u32;
                    }
                    return Ok(());
                }
                _ => {
                    return Err(format!(
                        "RP2040 boot ROM: unsupported floating point slot {slot}"
                    ))
                }
            };
            put(r, value);
            Ok(())
        }
    };
}

precision!(single, f32, 1, f64);
precision!(double, f64, 2, f32);
