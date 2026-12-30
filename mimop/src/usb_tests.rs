use super::*;
#[test]
fn packet_bounds_and_toggle() {
    assert_eq!(Packet::new(&[7; 64]).unwrap().bytes(), &[7; 64]);
    assert!(Packet::new(&[0; 65]).is_none());
    assert_eq!(Pid::Data0.toggle().toggle(), Pid::Data0);
}
