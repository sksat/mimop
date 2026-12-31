use super::*;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn both_powman_lines_reach_both_processors() {
        let mut s = Rp2350System::new();
        s.core1_running = true;
        sysctrl::write(&mut s.periph, 0x401000e8, 0x5afe000f, WriteKind::Normal, 0);
        s.settle_peripheral_irqs();
        assert_eq!(s.irq_lines, [3 << 44; 2]);
    }
}
