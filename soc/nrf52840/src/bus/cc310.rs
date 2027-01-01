use super::register;
use serde::{Deserialize, Serialize};

#[derive(Default, Serialize, Deserialize)]
pub(super) struct Host {
    enabled: u32,
    key: u32,
    locked: bool,
    lifecycle: Option<u32>,
    written: u8,
}
impl Host {
    pub fn valid(&self) -> bool {
        self.enabled <= 1
            && self.key <= 2
            && matches!(self.lifecycle, None | Some(0 | 2))
            && self.written <= 15
    }
    pub fn access(&mut self, o: u32, w: Option<u32>) -> Option<u32> {
        match (o, w) {
            (0x500, _) => register(&mut self.enabled, w, 1),
            _ if self.enabled == 0 => None,
            (0x1a38, _) => register(&mut self.key, w, 2),
            (0x1a4c, None | Some(0 | 1)) => {
                self.locked |= w == Some(1);
                Some(self.locked.into())
            }
            (0x1a50, None) => Some((self.written == 15).into()),
            // Only validity is observable. Keep key material out of snapshots.
            (0x1a50..=0x1a5c, Some(_)) if self.lifecycle.is_some() => {
                self.written |= 1 << ((o - 0x1a50) / 4);
                Some(0)
            }
            (0x1a60, Some(v @ (0 | 2))) => {
                self.lifecycle.get_or_insert(v);
                Some(0)
            }
            (0x1a60, None) => Some(self.lifecycle.map_or(2, |v| v | 256)),
            _ => None,
        }
    }
}
