//! FIPS 197. State bytes are in column order.
const fn double(x: u8) -> u8 {
    (x << 1) ^ if x & 128 != 0 { 0x1b } else { 0 }
}

const fn boxes() -> ([u8; 256], [u8; 256]) {
    let mut forward = [0; 256];
    let mut inverse = [0; 256];
    // Powers of 03 and its inverse f6 cover the nonzero field elements.
    let (mut x, mut y) = (1u8, 1u8);
    forward[0] = 0x63;
    inverse[0x63] = 0;
    loop {
        let s =
            y ^ y.rotate_left(1) ^ y.rotate_left(2) ^ y.rotate_left(3) ^ y.rotate_left(4) ^ 0x63;
        forward[x as usize] = s;
        inverse[s as usize] = x;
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
    (forward, inverse)
}
const S: ([u8; 256], [u8; 256]) = boxes();

fn transform(i: usize, nk: usize, w: u32) -> u32 {
    let sub = |x: u32| u32::from_be_bytes(x.to_be_bytes().map(|b| S.0[b as usize]));
    if i.is_multiple_of(nk) {
        let rc = (1..i / nk).fold(1, |v, _| double(v));
        sub(w.rotate_left(8)) ^ ((rc as u32) << 24)
    } else if nk == 8 && i % nk == 4 {
        sub(w)
    } else {
        w
    }
}

/// RM0433 §35.4.7. Decryption starts with the final Nk words, even
/// when software omitted key preparation.
fn expand(key: &[u32], reverse: bool) -> ([u32; 60], usize) {
    let nk = key.len();
    let end = 4 * (nk + 7);
    let mut w = [0; 60];
    if reverse {
        w[end - nk..end].copy_from_slice(key);
        for i in (nk..end).rev() {
            w[i - nk] = w[i] ^ transform(i, nk, w[i - 1])
        }
    } else {
        w[..nk].copy_from_slice(key);
        for i in nk..end {
            w[i] = w[i - nk] ^ transform(i, nk, w[i - 1])
        }
    }
    (w, end)
}
pub(crate) fn prepare(key: &mut [u32]) {
    let (w, end) = expand(key, false);
    key.copy_from_slice(&w[end - key.len()..end])
}
fn mix(state: &mut [u8; 16], inverse: bool) {
    for c in state.as_chunks_mut::<4>().0 {
        if inverse {
            // MixColumns squared couples only opposite rows.
            for i in 0..2 {
                let t = double(double(c[i] ^ c[i + 2]));
                c[i] ^= t;
                c[i + 2] ^= t;
            }
        }
        let all = c[0] ^ c[1] ^ c[2] ^ c[3];
        let first = c[0];
        for i in 0..4 {
            c[i] ^= all ^ double(c[i] ^ if i == 3 { first } else { c[i + 1] })
        }
    }
}
pub(crate) fn block(key: &[u32], input: u128, decrypt: bool) -> u128 {
    let (w, end) = expand(key, decrypt);
    let rounds = end / 4 - 1;
    let mut state = input.to_be_bytes();
    for step in 0..=rounds {
        let round = if decrypt { rounds - step } else { step };
        if step != 0 {
            let prev = state;
            state = std::array::from_fn(|i| {
                let row = i % 4;
                if decrypt {
                    S.1[prev[(i + 16 - 4 * row) % 16] as usize]
                } else {
                    S.0[prev[(i + 4 * row) % 16] as usize]
                }
            });
            if !decrypt && step != rounds {
                mix(&mut state, false)
            }
        }
        for (i, b) in state.iter_mut().enumerate() {
            *b ^= w[4 * round + i / 4].to_be_bytes()[i % 4]
        }
        if decrypt && step != 0 && step != rounds {
            mix(&mut state, true)
        }
    }
    u128::from_be_bytes(state)
}
