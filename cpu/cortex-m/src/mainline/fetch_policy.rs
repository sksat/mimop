use essiun_core::bus::BusAccessor;

pub trait FetchPolicy<Ctx, B> {
    /// Live executable bytes starting at `addr`, clipped to `max_len` and
    /// the current window end. Refill on a miss, returning None if unavailable.
    fn code_bytes<'b>(
        &mut self,
        _bus: &'b B,
        _ctx: &Ctx,
        _addr: u32,
        _max_len: u32,
    ) -> Option<&'b [u8]> {
        None
    }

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
