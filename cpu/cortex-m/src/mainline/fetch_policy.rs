use essiun_core::bus::BusAccessor;

pub trait FetchPolicy<Ctx, B> {
    fn word(&mut self, _bus: &B, _ctx: &Ctx, _addr: u32) -> Option<u32> {
        None
    }

    fn halfword(&mut self, bus: &B, ctx: &Ctx, addr: u32) -> Option<u16>;
}

pub struct DirectFetch;

impl<Ctx, B: BusAccessor<Ctx>> FetchPolicy<Ctx, B> for DirectFetch {
    #[inline(always)]
    fn halfword(&mut self, bus: &B, ctx: &Ctx, addr: u32) -> Option<u16> {
        bus.fetch16_fast(ctx, addr)
    }
}
