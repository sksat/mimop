mod support;
use mimop_core::bus::{AccessWidth, BusAccessKind, BusAccessor, BusError};
use mimop_riscv::DecodeCache;
use mimop_riscv::hazard3::{Hart, Hazard3Config, Priv, StepOutcome};
use support::Ram;

struct FaultBus {
    ram: Ram,
    address: u32,
    store: bool,
}
impl BusAccessor<()> for FaultBus {
    fn probe(&self, c: &(), a: u32, w: AccessWidth, k: BusAccessKind) -> Result<(), BusError> {
        self.ram.probe(c, a, w, k)
    }
    fn read8(&mut self, c: &(), a: u32) -> Result<u8, BusError> {
        self.ram.read8(c, a)
    }
    fn read16(&mut self, c: &(), a: u32) -> Result<u16, BusError> {
        self.ram.read16(c, a)
    }
    fn read32(&mut self, c: &(), a: u32) -> Result<u32, BusError> {
        if !self.store && a == self.address {
            Err(BusError::Unmapped { address: a })
        } else {
            self.ram.read32(c, a)
        }
    }
    fn write8(&mut self, c: &(), a: u32, v: u8) -> Result<(), BusError> {
        self.ram.write8(c, a, v)
    }
    fn write16(&mut self, c: &(), a: u32, v: u16) -> Result<(), BusError> {
        self.ram.write16(c, a, v)
    }
    fn write32(&mut self, c: &(), a: u32, v: u32) -> Result<(), BusError> {
        if self.store && a == self.address {
            Err(BusError::Unmapped { address: a })
        } else {
            self.ram.write32(c, a, v)
        }
    }
}
#[test]
fn push_pop_partial_faults() {
    for store in [true, false] {
        for failing in [500, 504] {
            let mut bus = FaultBus {
                ram: Ram::new(),
                address: failing,
                store,
            };
            let insn = if store { 0xb862u16 } else { 0xba62u16 };
            bus.ram.load(0, &insn.to_le_bytes());
            for (a, v) in [(500, 11u32), (504, 22), (508, 33)] {
                bus.ram.load(a, &v.to_le_bytes());
            }
            let mut h = Hart::new(Hazard3Config::default());
            h.set_reg(2, if store { 512 } else { 496 });
            h.set_reg(1, 101);
            h.set_reg(8, 102);
            h.set_reg(9, 103);
            assert_eq!(
                h.step(&mut bus, &(), &mut DecodeCache::new()),
                StepOutcome::Trap {
                    mcause: if store { 7 } else { 5 }
                }
            );
            assert_eq!(h.csr_read_debug(0x341), Some(0));
            assert_eq!(h.reg(2), if store { 512 } else { 496 });
            if failing == 504 {
                if store {
                    assert_eq!(bus.ram.word(500), 101);
                    assert_eq!(bus.ram.word(504), 22);
                } else {
                    assert_eq!(h.reg(1), 11);
                    assert_eq!(h.reg(8), 102);
                }
            } else if !store {
                assert_eq!(h.reg(1), 101);
            }
        }
    }
}
#[test]
fn user_push_obeys_pmp() {
    let mut bus = Ram::new();
    bus.load(0, &0xb842u16.to_le_bytes());
    let mut h = Hart::new(Hazard3Config::default());
    h.csr_write_debug(0x3b0, 3);
    h.csr_write_debug(0x3a0, 0x1f);
    h.set_privilege(Priv::User);
    h.set_reg(2, 512);
    assert_eq!(
        h.step(&mut bus, &(), &mut DecodeCache::new()),
        StepOutcome::Trap { mcause: 7 }
    );
    assert_eq!(h.csr_read_debug(0x341), Some(0));
    assert_eq!(h.reg(2), 512);
}
