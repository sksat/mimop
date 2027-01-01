use super::*;

#[derive(Default, Serialize, Deserialize)]
pub(super) struct Ecb {
    pub signal: Signal,
    ptr: u32,
    output: [u8; 16],
}
impl Ecb {
    pub fn valid(&self) -> bool {
        self.signal.valid(3)
            && (self.signal.due.is_none() || Bus::sram_offset(self.ptr, 48).is_some())
    }
    pub fn access(&mut self, now: u64, ram: &Dma<'_>, o: u32, w: Option<u32>) -> Option<u32> {
        match (o, w) {
            (0, Some(1)) if self.signal.due.is_none() => {
                let i = Bus::sram_offset(self.ptr, 48)?;
                self.output = encrypt(
                    ram.get(i..i + 16)?.try_into().ok()?,
                    ram.get(i + 16..i + 32)?.try_into().ok()?,
                );
                self.signal.due = Some(now + 461);
            }
            (4, Some(1)) => {
                if self.signal.due.take().is_some() {
                    self.signal.raise(2)
                }
            }
            (0 | 4, None | Some(0)) => {}
            (0x504, _) if w.is_none() || self.signal.due.is_none() => {
                return register(&mut self.ptr, w, !0);
            }
            _ => return None,
        }
        Some(0)
    }
    pub fn finish(&mut self, ram: &mut Dma<'_>) -> Option<()> {
        let i = Bus::sram_offset(self.ptr, 48).unwrap();
        ram.get_mut(i + 32..i + 48)?.copy_from_slice(&self.output);
        self.signal.due = None;
        self.signal.raise(1);
        Some(())
    }
}

// FIPS 197, AES-128.
const fn double(x: u8) -> u8 {
    (x << 1) ^ if x & 128 != 0 { 0x1b } else { 0 }
}

const fn boxes() -> [u8; 256] {
    let mut forward = [0; 256];
    // Powers of 03 and its inverse f6 cover the nonzero field elements.
    let (mut x, mut y) = (1u8, 1u8);
    forward[0] = 0x63;
    loop {
        let s =
            y ^ y.rotate_left(1) ^ y.rotate_left(2) ^ y.rotate_left(3) ^ y.rotate_left(4) ^ 0x63;
        forward[x as usize] = s;
        x ^= double(x);
        y ^= y << 1;
        y ^= y << 2;
        y ^= y << 4;
        if y & 128 != 0 {
            y ^= 0x09
        }
        if x == 1 {
            break;
        }
    }
    forward
}
const S: [u8; 256] = boxes();

pub(super) fn encrypt(mut key: [u8; 16], mut state: [u8; 16]) -> [u8; 16] {
    let mut rc = 1;
    for round in 0..=10 {
        for i in 0..16 {
            state[i] ^= key[i]
        }
        if round == 10 {
            break;
        }
        let prev = state;
        for i in 0..16 {
            state[i] = S[prev[(i + 4 * (i % 4)) % 16] as usize]
        }
        if round != 9 {
            for col in state.as_chunks_mut::<4>().0 {
                let x = *col;
                let all = x[0] ^ x[1] ^ x[2] ^ x[3];
                for j in 0..4 {
                    col[j] ^= all ^ double(x[j] ^ x[(j + 1) % 4])
                }
            }
        }
        expand(&mut key, &mut rc)
    }
    state
}

fn expand(key: &mut [u8; 16], rc: &mut u8) {
    key[0] ^= *rc;
    *rc = double(*rc);
    for i in 0..4 {
        key[i] ^= S[key[12 + (i + 1) % 4] as usize]
    }
    for i in 4..16 {
        key[i] ^= key[i - 4]
    }
}

pub(super) fn decrypt(key: [u8; 16], mut state: [u8; 16]) -> [u8; 16] {
    const INV: [u8; 256] = {
        let mut inv = [0; 256];
        let mut i = 0;
        while i < 256 {
            inv[S[i] as usize] = i as u8;
            i += 1;
        }
        inv
    };
    let mut keys = [key; 11];
    let mut rc = 1;
    for i in 1..11 {
        keys[i] = keys[i - 1];
        expand(&mut keys[i], &mut rc);
    }
    for round in (0..=10).rev() {
        for (x, k) in state.iter_mut().zip(keys[round]) {
            *x ^= k;
        }
        if round == 0 {
            break;
        }
        if round != 10 {
            for col in state.as_chunks_mut::<4>().0 {
                let mut x = *col;
                for i in 0..2 {
                    let v = double(double(x[i] ^ x[i + 2]));
                    x[i] ^= v;
                    x[i + 2] ^= v;
                }
                let all = x[0] ^ x[1] ^ x[2] ^ x[3];
                for i in 0..4 {
                    col[i] = x[i] ^ all ^ double(x[i] ^ x[(i + 1) % 4]);
                }
            }
        }
        let old = state;
        for i in 0..16 {
            state[i] = INV[old[(i + 16 - 4 * (i % 4)) % 16] as usize];
        }
    }
    state
}
