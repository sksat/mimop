use essiun_core::bus::{BusAccessor, BusError, MockBus};
use essiun_cortex_m::mainline::MainlineProfile;
use essiun_cortex_m::mainline::decode_cache::DecodeCache;
use essiun_cortex_m::mainline::execute::{CpuError, execute_one, execute_one_cached};
use essiun_cortex_m::mainline::state::{CpuState, Registers};

pub const BASE: u32 = 0x2000_0000;

pub struct TestBus {
    pub ram: MockBus,
    pub fpcar: u32,
    pub fpccr: u32,
    pub fpdscr: u32,
    cpacr: u32,
}

impl<Ctx> BusAccessor<Ctx> for TestBus {
    fn read8(&mut self, ctx: &Ctx, address: u32) -> Result<u8, BusError> {
        self.ram.read8(ctx, address)
    }
    fn read16(&mut self, ctx: &Ctx, address: u32) -> Result<u16, BusError> {
        self.ram.read16(ctx, address)
    }
    fn read32(&mut self, ctx: &Ctx, address: u32) -> Result<u32, BusError> {
        self.ram.read32(ctx, address)
    }
    fn write8(&mut self, ctx: &Ctx, address: u32, value: u8) -> Result<(), BusError> {
        self.ram.write8(ctx, address, value)
    }
    fn write16(&mut self, ctx: &Ctx, address: u32, value: u16) -> Result<(), BusError> {
        self.ram.write16(ctx, address, value)
    }
    fn write32(&mut self, ctx: &Ctx, address: u32, value: u32) -> Result<(), BusError> {
        if address == 0xE000_EF34 {
            self.fpccr = value;
            return Ok(());
        }
        self.ram.write32(ctx, address, value)
    }
    fn read_sysreg32(&mut self, _ctx: &Ctx, address: u32) -> Result<u32, BusError> {
        Ok(match address {
            0xE000_ED88 => self.cpacr,
            0xE000_EF38 => self.fpcar,
            0xE000_EF34 => self.fpccr,
            0xE000_EF3C => self.fpdscr,
            _ => 0,
        })
    }
}

pub fn setup<P: MainlineProfile>(words: &[u16]) -> (CpuState<P>, MockBus) {
    let mut bus = MockBus::new(BASE, 0x1000);
    for (i, hw) in words.iter().enumerate() {
        bus.load(BASE + i as u32 * 2, &hw.to_le_bytes());
    }
    let state = CpuState::<P> {
        reg: {
            let mut reg = Registers::default();
            reg.set_pc(BASE);
            reg
        },
        ..Default::default()
    };
    (state, bus)
}

pub fn step<P: MainlineProfile>(
    state: &mut CpuState<P>,
    bus: &mut TestBus,
    cached: bool,
    cache: &mut DecodeCache<P>,
) -> Result<(), CpuError<P>> {
    if cached {
        execute_one_cached(state, bus, &(), &mut P::Ports::default(), cache)
    } else {
        execute_one(state, bus, &())
    }
}

pub fn with_bus<P: MainlineProfile>(words: &[u16], cpacr: u32) -> (CpuState<P>, TestBus) {
    let (state, ram) = setup::<P>(words);
    (
        state,
        TestBus {
            ram,
            cpacr,
            fpcar: 0,
            fpccr: 0,
            fpdscr: 0,
        },
    )
}
