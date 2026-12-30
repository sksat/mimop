use crate::common::*;
use mimop_stm32_common::ip::eth::reg::*;
use mimop_stm32h743::{
    bus::eth::Rmii,
    gpio::{Pad, PortId::*},
};

pub(super) const E: u32 = 0x4002_8000;
pub(super) const EN: u32 = R + 0xd8;
pub(super) const ALL: u32 = 7 << 15;
pub(super) const PM: u32 = 0x58000404;
pub(super) const RAM: u32 = 0x24000000;
pub(super) const ID: u32 = 0x2040d;
pub(super) const PADS: Rmii = Rmii {
    ref_clk: (A, 1),
    mdio: [(A, 2), (C, 1)],
    tx: [(G, 11), (G, 13), (B, 13)],
    rx: [(A, 7), (C, 4), (C, 5)],
};

pub(super) fn af(b: &mut Bus, (port, pin): Pad, on: bool) {
    let base = 0x58020000 + 1024 * port as u32;
    let mode = r(b, base);
    w(b, base, (mode & !(3 << (pin * 2))) | (2 << (pin * 2)));
    let a = base + 32 + (pin / 8) as u32 * 4;
    let v = r(b, a);
    let shift = pin % 8 * 4;
    w(
        b,
        a,
        (v & !(15 << shift)) | if on { 11 << shift } else { 0 },
    );
}
pub(super) fn setup(b: &mut Bus) {
    w(b, R + 0xe0, 0x47);
    w(b, R + 0xf4, 2);
    w(b, PM, 4 << 21);
    for pad in [PADS.ref_clk]
        .into_iter()
        .chain(PADS.mdio)
        .chain(PADS.tx)
        .chain(PADS.rx)
    {
        af(b, pad, true);
    }
    w(b, EN, ALL);
}
pub(super) fn connected(b: &mut Bus) {
    b.attach_ethernet(PADS, 0);
    b.plug_ethernet();
    setup(b);
}
pub(super) fn start(b: &mut Bus, tx: bool, buf: u32) {
    let desc = RAM + if tx { 0 } else { 128 };
    let regs = if tx {
        [DMACTXDLAR, DMACTXRLR, DMACTXDTPR, DMACTXCR]
    } else {
        [DMACRXDLAR, DMACRXRLR, DMACRXDTPR, DMACRXCR]
    };
    w(b, desc, buf);
    w(b, desc + 8, if tx { 0x8000003c } else { 0 });
    w(b, desc + 12, if tx { 0xb000003c } else { 0xc1000000 });
    w(b, E + MACCR, 0x6003);
    w(b, E + MACPFR, 1);
    w(b, E + DMACIER, 0x8041);
    for (reg, v) in regs
        .into_iter()
        .zip([desc, 3, desc + 16, if tx { 1 } else { 513 }])
    {
        w(b, E + reg, v);
    }
}
pub(super) const LINK: u64 = 6_400_000;
