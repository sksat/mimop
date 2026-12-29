mod mock_rsp;
use gdbstub::{conn::ConnectionExt, stub::GdbStub};
use mimop_gdb::{EventLoop, GdbTarget};
use mock_rsp::MockConn;
use std::io;
#[test]
fn register_packet_size() {
    let mut target = GdbTarget::new(super::program(&[0xe7fe]));
    let mut conn = MockConn::default();
    for packet in ["g", "D"] {
        conn.send_packet(packet);
    }
    GdbStub::new(&mut conn as &mut dyn ConnectionExt<Error = io::Error>)
        .run_blocking::<EventLoop<_, _>>(&mut target)
        .unwrap();
    assert_eq!(conn.responses()[0].len(), super::REGISTER_BYTES * 2);
}
