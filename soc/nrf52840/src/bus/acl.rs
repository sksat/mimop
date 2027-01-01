use super::*;
#[derive(Default, Serialize, Deserialize)]
pub(super) struct Region {
    words: [u32; 3],
    written: u8,
    from: u64,
}
impl Bus {
    pub(super) fn acl_config(&mut self, o: u32, w: Option<u32>) -> Option<u32> {
        let r = &mut self.acl[((o - 0x800) / 16) as usize];
        let field = ((o & 15) / 4) as usize;
        let reg = r.words.get_mut(field)?;
        if let Some(v) = w
            && r.written & (1 << field) == 0
            && (field == 0 || v != 0)
        {
            match field {
                0 if v >= 0x100000 || v % 4096 != 0 => return None,
                1 if v > 0x80000 || v % 4096 != 0 => return None,
                2 if v > 3 => return None,
                _ => {}
            }
            *reg = v;
            r.written |= 1 << field;
            if r.written == 7 {
                r.from = self.now.saturating_add(2);
                self.acl_enabled = true;
            }
        }
        Some(*reg)
    }
    #[inline]
    pub(crate) fn denied(&self, a: u32, n: u32, perm: u32) -> bool {
        self.acl_enabled
            && a < 0x100000
            && self.acl.iter().any(|r| {
                let [base, len, mask] = r.words;
                r.written == 7
                    && self.now >= r.from
                    && mask & perm != 0
                    && a < base + len
                    && base < a + n
            })
    }
    pub(crate) fn denied_write(&self, a: u32, v: u32) -> bool {
        match a {
            0x4001e508 | 0x4001e510 | 0x4001e518 => self.denied(v, 4096, 1),
            0x4001e50c => self.denied(0, 0x100000, 1),
            _ => self.denied(a, 4, 1),
        }
    }
}
