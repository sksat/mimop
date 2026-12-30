use super::*;
use crate::components::ethernet::EthernetPort;

#[test]
fn impossible_snapshots() {
    let mut port = EthernetPort::default();
    port.rx.push_back(vec![0; 60]);
    assert!(!port.valid());
    port.set_plugged(true);
    port.rx.push_back(vec![0; 13]);
    assert!(!port.valid());
    let mut p = Lan8742a::new(0, 1000);
    p.regs[30] = 1;
    assert!(!p.valid());
    p.regs[30] = 0;
    p.phase = Phase::Up(6);
    assert!(!p.valid());
    p.phase = Phase::Down;
    p.hz = 0;
    assert!(!p.valid());
}
