//! Injected conversion contexts shared by RM0351 §18.4.21 and RM0433 §25.4.22.
//! The SoC keeps the visible head in JSQR so reads and trigger selection agree.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct InjectedQueue {
    occupied: bool,
    next: Option<u32>,
}

impl InjectedQueue {
    pub fn empty(&self) -> bool {
        !self.occupied
    }

    pub fn full(&self) -> bool {
        self.next.is_some()
    }

    pub fn push(&mut self, head: &mut u32, context: u32) -> bool {
        if self.full() {
            return false;
        }
        if self.occupied {
            self.next = Some(context);
        } else {
            self.occupied = true;
            *head = context;
        }
        true
    }

    pub fn complete(&mut self, head: &mut u32, allow_empty: bool) {
        if let Some(next) = self.next.take() {
            *head = next;
        } else {
            self.flush(head, allow_empty);
        }
    }

    pub fn flush(&mut self, head: &mut u32, allow_empty: bool) {
        self.next = None;
        if allow_empty {
            self.occupied = false;
            *head = 0;
        }
    }

    pub fn valid(&self, head: u32, enabled: bool, validate: impl Fn(u32) -> bool) -> bool {
        if !enabled {
            return self.empty() && !self.full();
        }
        if self.empty() {
            return head == 0 && !self.full();
        }
        validate(head) && self.next.is_none_or(validate)
    }
}

/// Host channel numbers are independent of each converter's hardware mux.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Internal {
    pub temperature: Option<u32>,
    pub reference: Option<u32>,
    pub battery: Option<u32>,
}
impl Internal {
    pub fn get(&self, channel: u8) -> Option<u32> {
        match channel {
            250 => self.temperature,
            251 => self.reference,
            252 => self.battery,
            _ => None,
        }
    }
    pub fn set(&mut self, channel: u8, mv: Option<u32>) {
        let slot = match channel {
            250 => &mut self.temperature,
            251 => &mut self.reference,
            252 => &mut self.battery,
            _ => return,
        };
        *slot = mv.map(|v| v.min(3300));
    }
    pub fn valid(&self) -> bool {
        [self.temperature, self.reference, self.battery]
            .into_iter()
            .flatten()
            .all(|mv| mv <= 3300)
    }
}
