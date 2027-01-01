use super::*;

// PS §6.6. nrf52840.svd CRYPTOCELL.ENABLE, CC_MISC.PKA_CLK, CC_HOST_RGF.IRR,
// CC_PKA.MEMORY_MAP, PKA_L, PKA_SRAM_{WADDR,WDATA,RADDR,RDATA}, OPCODE and PKA_DONE.
#[test]
fn mapped_operands() {
    use crate::contracts::CC;
    use mimop::bus::BusAccessor;
    let mut b = Bus::default();
    b.write32(&(), 0x5002a500, 1).unwrap();
    for (o, v) in [
        (0x81c, 1),
        (0x90, 64),
        (0, 0),
        (4, 2),
        (8, 4),
        (12, 6),
        (0xd4, 0),
    ] {
        b.write32(&(), CC + o, v).unwrap();
    }
    for word in [17, 0, 5, 0, 3, 0] {
        b.write32(&(), CC + 0xd8, word).unwrap();
    }
    for (op, result) in [
        (4, 8),
        (5, 2),
        (8, 1),
        (9, 7),
        (10, 6),
        (16, 15),
        (17, 15),
        (19, 6),
        (20, 1),
    ] {
        b.write32(&(), CC + 0x80, op << 27 | 1 << 18 | 2 << 12 | 3 << 6)
            .unwrap();
        assert_eq!(b.read32(&(), CC + 0xb4).unwrap(), 1);
        b.write32(&(), CC + 0xe4, 6).unwrap();
        assert_eq!(b.read32(&(), CC + 0xdc).unwrap(), result);
        assert_eq!(b.read32(&(), CC + 0xdc).unwrap(), 0);
    }
    b.write32(&(), CC + 0x80, 0).unwrap();
    assert_ne!(b.read32(&(), CC + 0xa00).unwrap() & 512, 0);
}

#[derive(Serialize, Deserialize)]
pub(super) struct Pka {
    pub clock: u32,
    map: [u32; 32],
    length: [u32; 8],
    special: u32,
    read: u32,
    write: u32,
    status: u32,
    ram: Vec<u32>,
}
impl Default for Pka {
    fn default() -> Self {
        Self {
            clock: 0,
            map: [0; 32],
            length: [0; 8],
            special: 1 << 5 | 30 << 10 | 31 << 15,
            read: 0,
            write: 0,
            status: 0,
            ram: vec![],
        }
    }
}
type Words = Vec<u32>;
fn add(a: &[u32], b: &[u32], sub: bool) -> (Words, bool) {
    let mut c = u64::from(sub);
    let v = a
        .iter()
        .zip(b)
        .map(|(&x, &y)| {
            c += u64::from(x) + u64::from(if sub { !y } else { y });
            let low = c as u32;
            c >>= 32;
            low
        })
        .collect();
    (v, c != 0)
}
fn mul(a: &[u32], b: &[u32]) -> Words {
    let mut p = vec![0; a.len() + b.len()];
    for (i, &x) in a.iter().enumerate() {
        let mut carry = 0;
        for (j, &y) in b.iter().enumerate() {
            let v = u64::from(x) * u64::from(y) + u64::from(p[i + j]) + carry;
            p[i + j] = v as u32;
            carry = v >> 32;
        }
        p[i + b.len()] = carry as u32;
    }
    p
}
fn div(a: &[u32], b: &[u32]) -> Option<(Words, Words)> {
    if b.iter().all(|&x| x == 0) {
        return None;
    }
    let mut q = vec![0; a.len()];
    let mut r = vec![0; b.len()];
    for i in (0..a.len() * 32).rev() {
        let mut carry = a[i / 32] >> (i % 32) & 1;
        for x in &mut r {
            let next = *x >> 31;
            *x = *x << 1 | carry;
            carry = next;
        }
        if carry != 0 || r.iter().rev().cmp(b.iter().rev()).is_ge() {
            r = add(&r, b, true).0;
            q[i / 32] |= 1 << (i % 32);
        }
    }
    Some((q, r))
}
fn modulo(a: &[u32], n: &[u32]) -> Option<Words> {
    Some(div(a, n)?.1)
}
fn difference(a: &[u32], b: &[u32], n: &[u32]) -> Words {
    let (d, c) = add(a, b, true);
    if c { d } else { add(&d, n, false).0 }
}
fn inverse(a: &[u32], n: &[u32]) -> Option<Words> {
    let (mut r, mut s) = (n.to_vec(), modulo(a, n)?);
    let (mut x, mut y) = (vec![0; n.len()], vec![0; n.len()]);
    y[0] = 1;
    while s.iter().any(|&v| v != 0) {
        let (q, t) = div(&r, &s)?;
        let v = difference(&x, &modulo(&mul(&q, &y), n)?, n);
        (r, s, x, y) = (s, t, y, v);
    }
    (r[0] == 1 && r[1..].iter().all(|&v| v == 0)).then_some(x)
}
impl Pka {
    pub fn access(&mut self, o: u32, w: Option<u32>) -> Option<u32> {
        if self.clock == 0 {
            return None;
        }
        if self.ram.is_empty() {
            self.ram.resize(1024, 0);
        }
        match o {
            0..=0x7c if w.is_none_or(|v| v & !0x3fe == 0) => {
                register(&mut self.map[o as usize / 4], w, 0x3fe)
            }
            0x80 => {
                self.run(w?)?;
                Some(0)
            }
            0x84 => register(&mut self.special, w, 0xfffff),
            0x88 if w.is_none() => Some(self.status),
            0x8c if w.is_some() => {
                *self = Self {
                    clock: 1,
                    ..Default::default()
                };
                Some(0)
            }
            0x90..=0xac => register(&mut self.length[(o - 0x90) as usize / 4], w, 8191),
            0xb0 | 0xb4 if w.is_none() => Some(1),
            0xd4 => register(&mut self.write, w, 1023),
            0xd8 => {
                *self.ram.get_mut(self.write as usize)? = w?;
                self.write += 1;
                Some(0)
            }
            0xdc if w.is_none() => {
                let v = *self.ram.get(self.read as usize)?;
                self.read += 1;
                Some(v)
            }
            0xe4 => register(&mut self.read, w, 1023),
            _ => None,
        }
    }
    fn run(&mut self, cmd: u32) -> Option<()> {
        let op = cmd >> 27;
        if op == 0 {
            return Some(());
        }
        let bits = self.length[(cmd >> 24 & 7) as usize];
        if bits == 0 || bits > 8191 {
            return None;
        }
        let size = bits.div_ceil(32) as usize;
        let mask = u32::MAX >> ((32 - bits % 32) % 32);
        let operand = |id: u32| -> Option<Words> {
            let i = self.map[(id & 31) as usize] as usize;
            let mut v = if id & 32 == 0 {
                self.ram.get(i..i + size)?.to_vec()
            } else {
                let mut v = vec![0; size];
                v[0] = id & 31;
                v
            };
            v[size - 1] &= mask;
            Some(v)
        };
        let a = operand(cmd >> 18)?;
        let b = operand(cmd >> 12)?;
        let n = operand(self.special & 31)?;
        let mut carry = false;
        let mut out = match op {
            4 | 5 => {
                let (v, c) = add(&a, &b, op == 5);
                carry = c;
                v
            }
            6 => {
                let (mut v, c) = add(&a, &b, false);
                v.push(c.into());
                modulo(&v, &n)?
            }
            7 => difference(&modulo(&a, &n)?, &modulo(&b, &n)?, &n),
            8..=10 => a
                .iter()
                .zip(&b)
                .map(|(x, y)| match op {
                    8 => x & y,
                    9 => x | y,
                    _ => x ^ y,
                })
                .collect(),
            12..=15 => {
                let shift = (b[0] & 31) + 1;
                let mut result = vec![0; size];
                for bit in 0..bits {
                    let source = if op < 14 {
                        Some(bit + shift)
                    } else {
                        bit.checked_sub(shift)
                    };
                    let value = match source {
                        Some(j) if j < bits => a[j as usize / 32] >> (j % 32) & 1,
                        _ => op & 1,
                    };
                    result[bit as usize / 32] |= value << (bit % 32);
                }
                let last = if op < 14 {
                    Some(shift - 1)
                } else {
                    bits.checked_sub(shift)
                };
                carry = match last {
                    Some(j) if j < bits => a[j as usize / 32] >> (j % 32) & 1 != 0,
                    _ => op & 1 != 0,
                };
                result
            }
            16 => mul(&a, &b),
            17 => modulo(&mul(&a, &b), &n)?,
            19 => {
                let mut v = vec![0; size];
                v[0] = 1;
                let top = b.iter().rposition(|&x| x != 0).map_or(0, |i| (i + 1) * 32);
                for i in (0..top).rev() {
                    v = modulo(&mul(&v, &v), &n)?;
                    if b[i / 32] >> (i % 32) & 1 != 0 {
                        v = modulo(&mul(&v, &a), &n)?;
                    }
                }
                modulo(&v, &n)?
            }
            20 => {
                if b.iter().all(|&x| x == 0) {
                    self.status = op << 16 | 1 << 14;
                    return Some(());
                }
                div(&a, &b)?.0
            }
            21 => inverse(&b, &n)?,
            22 => modulo(&mul(&a, &inverse(&b, &n)?), &n)?,
            23 if bits.is_multiple_of(32) => mul(&a, &b)[size..].to_vec(),
            24 | 25 => {
                let mut p = mul(&a, &b);
                let mut c = operand(cmd & 31)?;
                c.resize(p.len(), 0);
                p = add(&p, &c, false).0;
                if op == 24 { modulo(&p, &n)? } else { p }
            }
            27 => modulo(&a, &n)?,
            _ => return None,
        };
        out.truncate(size);
        if op == 4 {
            carry |= out[size - 1] & !mask != 0;
        }
        out[size - 1] &= mask;
        let zero = out.iter().all(|&x| x == 0);
        self.status = op << 16
            | u32::from(zero) << 12
            | u32::from(carry) << 9
            | ((out[size - 1] >> ((bits - 1) % 32)) & 1) << 8;
        if (12..=15).contains(&op) {
            let top = (0..bits.min(4)).fold(0, |acc, i| {
                let j = bits - 1 - i;
                acc << 1 | (out[j as usize / 32] >> (j % 32) & 1)
            });
            self.status |= (out[0] & 15) << 4 | top;
        }
        if cmd & 2048 == 0 {
            let i = self.map[(cmd >> 6 & 31) as usize] as usize;
            self.ram.get_mut(i..i + size)?.copy_from_slice(&out);
        }
        Some(())
    }
}

// PS §6.6 and nrf52840.svd CC_PKA.OPCODE, PKA_STATUS.ALU_{MSB,LSB}_4BITS.
#[test]
fn shift_across_partial_word() {
    let mut p = Pka {
        clock: 1,
        ..Default::default()
    };
    p.access(0x90, Some(36)).unwrap();
    p.map[1] = 2;
    for (op, lo, hi) in [
        (12, 0x80000000, 0),
        (13, 0x80000000, 8),
        (14, 2, 2),
        (15, 3, 2),
    ] {
        p.ram[..2].copy_from_slice(&[1, 1]);
        p.run(op << 27 | 32 << 12 | 1 << 6).unwrap();
        assert_eq!(&p.ram[2..4], &[lo, hi]);
        assert_eq!(p.status & 255, (lo & 15) << 4 | hi);
    }
}
