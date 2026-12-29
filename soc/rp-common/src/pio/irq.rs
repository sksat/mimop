use super::v1::SmExtension;

pub trait IrqPort {
    const V1: bool;
    fn new(flags: u32) -> Self;
    fn configure(&mut self, _: SmExtension) {}
    fn config(&self) -> SmExtension {
        SmExtension::default()
    }
    fn raised(&self, i: u8) -> bool;
    fn set(&mut self, i: u8);
    fn clear(&mut self, i: u8);
    fn commit(self, flags: &mut u8);
    fn input(&self, pins: u32, base: u8) -> u32 {
        let count = self.config().in_count;
        if count == 0 {
            pins
        } else {
            pins & ((1u32 << count) - 1).rotate_left(base.into())
        }
    }
}
impl IrqPort for u8 {
    const V1: bool = false;
    fn new(flags: u32) -> Self {
        flags as u8
    }
    fn raised(&self, i: u8) -> bool {
        *self & (1 << i) != 0
    }
    fn set(&mut self, i: u8) {
        *self |= 1 << i;
    }
    fn clear(&mut self, i: u8) {
        *self &= !(1 << i);
    }
    fn commit(self, flags: &mut u8) {
        *flags = self;
    }
}
