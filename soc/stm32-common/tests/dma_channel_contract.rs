use mimop_stm32_common::ip::dma_channel::{self as dma, ChannelDma, ChannelDmaPort, DmaPortError};
use proptest::prelude::*;

struct Port<const M: usize> {
    dma: ChannelDma<7, M>,
    mem: [u8; 256],
    requests: [bool; 7],
    clock: bool,
    fail: bool,
    dirty: usize,
    completed: Vec<usize>,
    order: Vec<usize>,
}
impl<const M: usize> Port<M> {
    fn new() -> Self {
        Self {
            dma: ChannelDma::new(),
            mem: [0; 256],
            requests: [false; 7],
            clock: true,
            fail: false,
            dirty: 0,
            completed: vec![],
            order: vec![],
        }
    }
    fn configure(&mut self, ch: usize, count: u32, par: u32, mar: u32, ccr: u32) {
        let base = dma::reg::CHANNEL_BASE + ch as u32 * dma::reg::CHANNEL_STRIDE;
        self.dma.write(base + 4, count, u32::MAX);
        self.dma.write(base + 8, par, u32::MAX);
        self.dma.write(base + 12, mar, u32::MAX);
        self.dma.write(base, ccr | dma::bit::EN, u32::MAX);
    }
}
impl<const M: usize> ChannelDmaPort<7, M> for Port<M> {
    fn dma(&self, _: usize) -> &ChannelDma<7, M> {
        &self.dma
    }
    fn dma_mut(&mut self, _: usize) -> &mut ChannelDma<7, M> {
        &mut self.dma
    }
    fn controller_clocked(&self, _: usize) -> bool {
        self.clock
    }
    fn request(&self, _: usize, ch: usize) -> bool {
        self.requests[ch]
    }
    fn read(&mut self, address: u32, width: usize) -> Result<u32, DmaPortError> {
        if self.fail || address as usize + width > self.mem.len() {
            return Err(DmaPortError);
        }
        let mut v = 0;
        for i in 0..width {
            v |= (self.mem[address as usize + i] as u32) << (8 * i);
        }
        Ok(v)
    }
    fn write(&mut self, address: u32, width: usize, value: u32) -> Result<(), DmaPortError> {
        if self.fail || address as usize + width > self.mem.len() {
            return Err(DmaPortError);
        }
        for i in 0..width {
            self.mem[address as usize + i] = (value >> (8 * i)) as u8;
        }
        Ok(())
    }
    fn dma_irq_dirty(&mut self) {
        self.dirty += 1
    }
    fn transfer_complete(&mut self, _: usize, ch: usize) {
        self.completed.push(ch)
    }
    fn item_transferred(&mut self, _: usize, ch: usize) {
        self.order.push(ch)
    }
}

#[test]
fn directions_priority_and_bounded_service() {
    let mut p = Port::<0>::new();
    p.mem[16] = 0x41;
    p.mem[32] = 0x52;
    p.configure(0, 2, 16, 64, dma::bit::MINC);
    p.configure(1, 1, 80, 32, dma::bit::DIR | 3 << 12);
    p.requests[0] = true;
    p.requests[1] = true;
    dma::service(&mut p, 0);
    assert_eq!(p.order, vec![1, 0]);
    assert_eq!(p.mem[80], 0x52);
    assert_eq!(p.mem[64], 0x41);
    assert_eq!(p.dma.read(dma::reg::CHANNEL_BASE + 4), 1);
}
#[test]
fn circular_flags_irq_and_clear() {
    let mut p = Port::<0>::new();
    p.mem[16] = 9;
    p.requests[0] = true;
    p.configure(
        0,
        2,
        16,
        64,
        dma::bit::CIRC | dma::bit::MINC | dma::bit::HTIE | dma::bit::TCIE,
    );
    dma::service(&mut p, 0);
    assert!(p.dma.irq(0));
    assert_eq!(p.dma.read(0) & 0xf, 0x5);
    dma::service(&mut p, 0);
    assert_eq!(p.dma.read(0) & 0xf, 0x7);
    assert_eq!(p.completed, [0]);
    assert_eq!(p.dma.read(dma::reg::CHANNEL_BASE + 4), 2);
    p.dma.write(dma::reg::IFCR, 1, u32::MAX);
    assert_eq!(p.dma.read(0) & 0xf, 0);
    assert!(!p.dma.irq(0));
    dma::service(&mut p, 0);
    assert_eq!(p.order.len(), 3);
}
#[test]
fn error_write_protection_zero_count_and_mem2mem() {
    let mut p = Port::<0>::new();
    p.mem[16] = 0xaa;
    p.configure(0, 1, 16, 64, dma::bit::TEIE);
    p.dma.write(dma::reg::CHANNEL_BASE + 8, 20, u32::MAX);
    assert_eq!(p.dma.read(dma::reg::CHANNEL_BASE + 8), 16);
    p.dma.write(dma::reg::CHANNEL_BASE + 4, 4, u32::MAX);
    p.dma.write(dma::reg::CHANNEL_BASE + 12, 20, u32::MAX);
    assert_eq!(p.dma.read(dma::reg::CHANNEL_BASE + 4), 1);
    assert_eq!(p.dma.read(dma::reg::CHANNEL_BASE + 12), 64);
    p.requests[0] = true;
    p.fail = true;
    dma::service(&mut p, 0);
    assert_eq!(p.dma.read(0) & 0xf, 9);
    assert!(p.dma.irq(0));
    assert_eq!(p.dma.read(8) & 1, 0);
    p.dma.write(8, dma::bit::EN, u32::MAX);
    assert_eq!(p.dma.read(8) & 1, 0);
    p.dma.write(dma::reg::IFCR, 8, u32::MAX);
    assert!(!p.dma.irq(0));
    assert_eq!(p.dma.read(dma::reg::ISR) & 15, 0);
    p.fail = false;
    p.configure(1, 1, 16, 96, dma::bit::MEM2MEM);
    dma::service(&mut p, 0);
    assert_eq!(p.mem[96], 0xaa);
    p.configure(2, 0, 16, 100, 0);
    dma::service(&mut p, 0);
    assert_eq!(p.dma.read(8 + 2 * 20) & 1, 1);
    assert_eq!(p.dma.read(8 + 2 * 20 + 4), 0);
}
#[test]
fn packing_byte_to_word_and_word_to_halfword() {
    let mut p = Port::<0>::new();
    p.mem[16] = 0x12;
    p.requests[0] = true;
    p.configure(0, 4, 16, 64, dma::bit::MINC | 2 << 10);
    for _ in 0..4 {
        dma::service(&mut p, 0)
    }
    assert_eq!(
        &p.mem[64..80],
        &[0x12, 0, 0, 0, 0x12, 0, 0, 0, 0x12, 0, 0, 0, 0x12, 0, 0, 0]
    );
    p.mem[24..28].copy_from_slice(&[1, 2, 3, 4]);
    p.configure(1, 2, 24, 80, dma::bit::MINC | 2 << 8 | 1 << 10);
    p.requests[1] = true;
    for _ in 0..2 {
        dma::service(&mut p, 0)
    }
    assert_eq!(&p.mem[80..84], &[1, 2, 1, 2]);
}

#[test]
fn start_validation_and_equal_priority() {
    let mut p = Port::<0>::new();
    p.mem[16] = 3;
    p.configure(1, 1, 16, 72, 0);
    p.configure(0, 1, 16, 64, 0);
    assert_eq!(dma::validate_start(&p, 0, 0), dma::DmaStart::Valid);
    p.requests[0] = true;
    p.requests[1] = true;
    dma::service(&mut p, 0);
    assert_eq!(p.order, [0, 1]);
    p.dma.write(dma::reg::IFCR, 0xf, u32::MAX);
    p.dma.write(dma::reg::CHANNEL_BASE, 0, u32::MAX);
    p.dma.write(dma::reg::CHANNEL_BASE, 3 << 8, u32::MAX);
    p.dma
        .write(dma::reg::CHANNEL_BASE, 3 << 8 | dma::bit::EN, u32::MAX);
    assert_eq!(
        dma::validate_start(&p, 0, 0),
        dma::DmaStart::Unsupported("DMA reserved data width")
    );
}
proptest! {
    #[test]
    fn service_boundary_equivalence(seq in proptest::collection::vec(any::<bool>(), 0..32), split in 0usize..32) {
        let mut a=Port::<0>::new(); a.mem[16]=7; a.configure(0,5,16,64,dma::bit::CIRC|dma::bit::MINC); let mut b=Port::<0>::new(); b.mem[16]=7; b.configure(0,5,16,64,dma::bit::CIRC|dma::bit::MINC);
        for &level in &seq { a.requests[0]=level; dma::service(&mut a,0); }
        for chunk in seq.chunks(split.max(1)) {for &level in chunk {b.requests[0]=level; dma::service(&mut b,0)}}
        prop_assert_eq!(a.mem,b.mem); prop_assert_eq!(a.dma.read(0),b.dma.read(0)); prop_assert_eq!(a.dma.read(12),b.dma.read(12));
    }
}

#[test]
fn bdma_switches_targets_and_protects_active_registers() {
    use dma::bit::*;
    let mut p = Port::<7>::new();
    p.dma.write(24, 80, !0);
    p.configure(0, 2, 16, 64, DBM | CIRC | MINC);
    p.requests[0] = true;
    for (a, v) in [(8, EN | CT), (12, 3), (16, 0), (20, 12), (24, 90)] {
        p.dma.write(a, v, !0);
    }
    assert_eq!(p.dma.read(8), EN | DBM | CIRC | MINC);
    for i in 1..=4 {
        p.mem[16] = i;
        dma::service(&mut p, 0);
        assert_eq!(p.dma.read(8) & CT != 0, (2..4).contains(&i));
        if i == 2 {
            p.dma.write(20, 100, !0);
            p.dma.write(24, 120, !0);
        }
    }
    assert_eq!(&p.mem[64..66], &[1, 2]);
    assert_eq!(&p.mem[90..92], &[3, 4]);
    assert_eq!(p.dma.read(12), 2);
    assert_eq!(p.dma.read(20), 100);
    assert!(p.dma.valid_saved_state());
    let mut legacy = ChannelDma::<7>::new();
    legacy.write(8, DBM | CT, !0);
    legacy.write(24, 90, !0);
    assert_eq!((legacy.read(8), legacy.read(24)), (0, 0));
}
