use super::*;
use std::io::Cursor;

use essiun_bmp::BmpServer;
fn make_server(input: &[u8]) -> BmpServer<Target, Cursor<Vec<u8>>, Vec<u8>> {
    BmpServer::new(
        Target {
            sys: Rp2040System::new(),
            running: false,
            limit: u64::MAX,
        },
        Cursor::new(input.to_vec()),
        vec![],
    )
}
#[test]
fn handshake() {
    let mut server = make_server(b"");
    let resp = server.handle_command(b"GA");
    assert!(resp.starts_with(b"essiun"));
}

#[test]
fn high_level_check() {
    let mut server = make_server(b"");
    let resp = server.handle_command(b"HC");
    assert_eq!(resp, b"3"); // Protocol V3 (ADIv5 always available)
}

#[test]
fn dp_read_dpidr() {
    let mut server = make_server(b"");
    // Hd00ff0000 — index=00, ff, addr=0000 (DPIDR)
    let resp = server.handle_command(b"Hd00ff0000");
    assert_eq!(
        std::str::from_utf8(&resp).unwrap(),
        format!("{:08x}", DP_DPIDR)
    );
}

#[test]
fn ap_read_idr() {
    let mut server = make_server(b"");
    // Ha0000<addr> — V0P style: apsel=00, addr=01FC (IDR at 0xFC with 0x100 flag)
    let resp = server.handle_command(b"Ha0001fc");
    assert_eq!(
        std::str::from_utf8(&resp).unwrap(),
        format!("{:08x}", MEM_AP_IDR)
    );
}

#[test]
fn memory_read_write() {
    let mut server = make_server(b"");

    // Write 4 bytes to SRAM
    // Hm + index(2) + apsel(2) + csw(8) + align(2) + offset(8) + count(8) + hex_data
    //      00         00         23000052   02         20000000     00000004   deadbeef
    let write_cmd = b"Hm000023000052022000000000000004deadbeef";
    let resp = server.handle_command(write_cmd);
    assert_eq!(resp, b"0"); // 0 = success

    // Read back 4 bytes
    // HM + index(2) + apsel(2) + csw(8) + offset(8) + count(8)
    //      00         00         23000052   20000000     00000004
    let read_cmd = b"HM0000230000522000000000000004";
    let resp = server.handle_command(read_cmd);
    assert_eq!(std::str::from_utf8(&resp).unwrap(), "deadbeef");
}

#[test]
fn get_voltage() {
    let mut server = make_server(b"");
    let resp = server.handle_command(b"GV");
    assert_eq!(resp, b"3300");
}
