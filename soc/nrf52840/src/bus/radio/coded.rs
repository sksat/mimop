//! Bluetooth Core Vol 6 Part B §3.3. Symbols are packed earliest first.
fn symbols(state: u8, s: usize) -> u8 {
    let a = ((state & 15).count_ones() & 1) as u8;
    let b = ((state & 13).count_ones() & 1) as u8;
    if s == 2 {
        a | b << 1
    } else {
        [12, 3][a as usize] | [12, 3][b as usize] << 4
    }
}

pub fn encode(bytes: &[u8], bits: usize, s: usize) -> Vec<u8> {
    let mut out = vec![0; ((bits + 3) * s).div_ceil(8)];
    let mut state = 0;
    for i in 0..bits + 3 {
        let bit = if i < bits {
            bytes[i / 8] >> (i % 8) & 1
        } else {
            0
        };
        state = state << 1 | bit;
        out[i * s / 8] |= symbols(state, s) << (i * s % 8);
    }
    out
}

pub fn prefix(address: &[u8], mode: u8) -> Vec<u8> {
    let mut bytes = address.to_vec();
    bytes.push(u8::from(mode == 6));
    let mut prefix = vec![0x3c; 10];
    prefix.extend(encode(&bytes, 34, 8));
    prefix
}

pub fn spread(mode: u8) -> usize {
    if mode == 6 { 2 } else { 8 }
}

// The three terminating zeros select state zero at the end of the trellis.
pub fn decode(data: &[u8], s: usize) -> Option<Vec<u8>> {
    let bits = (data.len() * 8 / s).checked_sub(3)? / 8 * 8;
    if ((bits + 3) * s).div_ceil(8) != data.len() {
        return None;
    }
    let mut path = vec![[0u8; 8]; bits + 3];
    let mut cost = [usize::MAX / 2; 8];
    cost[0] = 0;
    for (i, step) in path.iter_mut().enumerate() {
        let received = data[i * s / 8] >> (i * s % 8) & if s == 2 { 3 } else { 255 };
        let prev = cost;
        cost.fill(usize::MAX);
        for branch in 0..16u8 {
            let from = (branch >> 1) as usize;
            let to = (branch & 7) as usize;
            let distance = prev[from] + (received ^ symbols(branch, s)).count_ones() as usize;
            if distance < cost[to] {
                cost[to] = distance;
                step[to] = from as u8
            }
        }
    }
    let mut state = 0;
    let mut out = vec![0; bits / 8];
    for i in (0..path.len()).rev() {
        if i < bits {
            out[i / 8] |= (state & 1) << (i % 8)
        }
        state = path[i][state as usize];
    }
    Some(out)
}
