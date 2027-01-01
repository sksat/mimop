use super::*;

#[derive(Default, Serialize, Deserialize)]
pub(super) struct Target {
    pub sem: u32,
    pub status: u32,
    pub def: u32,
    pub second: u32,
    pub enabled: u32,
    pub matched: u32,
    pub errors: u32,
    pub prepared: [bool; 2],
    pub started: bool,
}

impl Master {
    pub fn selected(&self) -> bool {
        self.active
    }
    pub fn select(&mut self, selected: bool, c: &mut Context) -> Option<()> {
        if self.mode != 2 || self.active == selected {
            return Some(());
        }
        self.active = selected;
        if selected {
            if self.target.sem == 0 {
                self.rx.latch()?;
                self.tx.latch()?;
                self.target.sem = 2;
            }
        } else if self.target.sem >= 2 {
            let acquire = self.target.sem == 3 || self.shorts & 4 != 0;
            self.target.sem = 0;
            self.emit(c, 0x104);
            if acquire {
                self.acquire(c)
            }
        }
        Some(())
    }

    fn acquire(&mut self, c: &mut Context) {
        if self.target.sem >= 2 {
            self.target.sem = 3
        } else {
            self.target.sem = 1;
            self.emit(c, 0x128)
        }
    }

    pub fn exchange(&mut self, c: &mut Context, byte: u8) -> u8 {
        if self.target.sem < 2 {
            return self.target.def as u8;
        }
        let tx = if let Some(i) = self.tx.next() {
            *c.byte(i)
        } else {
            self.target.status |= 1;
            self.orc as u8
        };
        if let Some(i) = self.rx.next() {
            *c.byte(i) = byte;
            if !self.rx.pending() {
                self.emit(c, 0x110)
            }
        } else {
            self.target.status |= 2
        }
        tx
    }

    pub fn command(&mut self, c: &mut Context, address: u8, read: bool) -> bool {
        let Some(n) = [self.address, self.target.second]
            .into_iter()
            .enumerate()
            .position(|(i, a)| self.target.enabled & (1 << i) != 0 && a == address as u32)
        else {
            return false;
        };
        self.target.matched = n as u32;
        self.active = true;
        self.reading = read;
        self.target.started = false;
        self.emit(c, if read { 0x168 } else { 0x164 });
        self.suspended |= self.shorts & (1 << if read { 14 } else { 13 }) != 0;
        self.begin_data(c);
        true
    }

    fn begin_data(&mut self, c: &mut Context) {
        // embassy-nrf twis::setup_respond prepares TX while READ_SUSPEND holds SCL.
        if self.active
            && !self.suspended
            && !self.target.started
            && self.target.prepared[self.reading as usize]
        {
            self.target.prepared[self.reading as usize] = false;
            self.target.started = true;
            self.emit(c, if self.reading { 0x150 } else { 0x14c })
        }
    }

    pub fn stretching(&self) -> bool {
        self.mode == 9 && self.active && (self.suspended || !self.target.started)
    }
    pub fn end_command(&mut self, c: &mut Context) {
        if self.mode == 9 && self.active {
            self.active = false;
            self.suspended = false;
            self.target.started = false;
            self.emit(c, 0x104)
        }
    }
    fn target_error(&mut self, c: &mut Context, bits: u32) {
        self.target.errors |= bits;
        self.emit(c, 0x124)
    }
    pub fn receive(&mut self, c: &mut Context, b: u8) -> bool {
        if let Some(i) = self.rx.next() {
            *c.byte(i) = b;
            true
        } else {
            self.target_error(c, 1 | 4);
            false
        }
    }
    pub fn transmit(&mut self, c: &mut Context) -> u8 {
        if let Some(i) = self.tx.next() {
            *c.byte(i)
        } else {
            self.target_error(c, 8);
            self.orc as u8
        }
    }

    pub(super) fn target_task(&mut self, c: &mut Context, o: u32) -> Option<()> {
        match o {
            0x24 => self.acquire(c),
            0x28 if self.target.sem < 2 => self.target.sem = 0,
            0x14 => self.end_command(c),
            0x1c => self.suspended = true,
            0x20 => self.suspended = false,
            0x30 | 0x34 => {
                let tx = o == 0x34;
                if tx {
                    self.tx.latch()?
                } else {
                    self.rx.latch()?
                }
                self.target.prepared[tx as usize] = true;
            }
            _ => return None,
        }
        if self.mode == 9 {
            self.begin_data(c)
        }
        Some(())
    }
    pub(super) fn disable_target(&mut self) {
        self.target.sem = 1;
        self.target.prepared = [false; 2];
        self.target.started = false;
    }
}
