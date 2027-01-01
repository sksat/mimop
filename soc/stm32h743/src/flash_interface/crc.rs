//! RM0433 §4.3.12 and AN5507 Rev 3. Both banks feed one accumulator.
use super::*;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(super) struct FlashCrc {
    regs: [[u32; 3]; 2],
    sectors: [u8; 2],
    pub data: u32,
    pub pending: Option<(Tick, usize, u32)>,
}

impl FlashCrc {
    pub fn read(&self, i: usize, off: u32) -> u32 {
        if off == CRCDATAR {
            self.data
        } else {
            self.regs[i][((off - CRCCR) / 4) as usize]
        }
    }
    pub fn disable(&mut self, i: usize) {
        self.sectors[i] = 0;
        self.data = 0;
        if self.busy(i) {
            self.pending = None;
        }
    }
    pub fn busy(&self, i: usize) -> bool {
        self.pending.is_some_and(|p| p.1 == i)
    }
    pub fn write(
        &mut self,
        ctx: &Context,
        i: usize,
        b: &Bank,
        off: u32,
        v: u32,
        lanes: u32,
    ) -> Result<(), Error> {
        if self.pending.is_some() || b.cr & CRC_EN == 0 || b.busy() {
            return Err(Error::Unsupported("FLASH CRC disabled or busy"));
        }
        let reg = &mut self.regs[i];
        if off == CRCDATAR {
            return Ok(());
        }
        if off != CRCCR {
            let a = &mut reg[((off - CRCCR) / 4) as usize];
            *a = merge(*a, v, lanes, 0xffffc);
            return Ok(());
        }
        reg[0] = merge(reg[0], v, lanes, 0x300187);
        let commands = v & lanes;
        if commands & 0x20000 != 0 {
            self.data = 0;
        }
        if commands & 1024 != 0 {
            self.sectors[i] = 0;
        }
        if commands & 512 != 0 {
            self.sectors[i] |= 1 << (reg[0] & 7);
        }
        if commands & 128 != 0 {
            self.sectors[i] = 255;
        }
        if commands & 65536 == 0 {
            return Ok(());
        }
        let burst = 128usize << (2 * (reg[0] >> 20));
        let mut crc = self.data;
        let mut ticks = 0;
        let mut feed = |start: usize, end: usize| -> Result<(), Error> {
            if start >= end
                || b.areas.iter().any(|&a| area(a, start, end - start))
                || !b.clean(start, end - start)
            {
                return Err(Error::Unsupported(
                    "FLASH CRC invalid, protected or faulty range",
                ));
            }
            ticks += (end - start) / 4 + (end - start) / burst;
            for word in ctx.bytes[start..end].as_chunks::<4>().0 {
                crc ^= u32::from_le_bytes(*word);
                for _ in 0..32 {
                    crc = (crc << 1) ^ if crc >> 31 != 0 { 0x04c11db7 } else { 0 };
                }
                crc ^= 0x55555555;
            }
            Ok(())
        };
        if reg[0] & 384 != 0 {
            for sector in 0..8 {
                if self.sectors[i] & (1 << sector) != 0 {
                    feed(sector * SIZE / 8, (sector + 1) * SIZE / 8)?;
                }
            }
        } else {
            feed(
                reg[1] as usize & !(burst - 1),
                (reg[2] as usize + 4).next_multiple_of(burst),
            )?;
        }
        if ticks == 0 {
            return Err(Error::Unsupported("FLASH CRC empty sector list"));
        }
        self.pending = Some((Tick(ctx.now.0.saturating_add(ticks as u64)), i, crc));
        Ok(())
    }
}
