//! Run explicitly on a host that permits loopback TCP.
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader},
    process::{Command, Stdio},
};
use tungstenite::{Message, client::IntoClientRequest};

#[test]
#[ignore = "requires TCP"]
fn serve_opens_empty_and_switches_board() {
    let root = mimop_testkit::scratch::ScratchDir::new("serve-socket");
    std::fs::write(root.join("index.html"), "test").unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .args(["serve", "--web-root"])
        .arg(root.join("."))
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let stderr = BufReader::new(child.stderr.take().unwrap());
    let line = stderr
        .lines()
        .map(Result::unwrap)
        .find(|l| l.starts_with("Open "))
        .unwrap();
    let (addr, token) = line[12..].split_once("/#token=").unwrap();
    let mut req = format!("ws://{addr}/ws").into_client_request().unwrap();
    req.headers_mut()
        .insert("Origin", format!("http://{addr}").parse().unwrap());
    let (mut socket, _) = tungstenite::connect(req).unwrap();
    socket
        .send(Message::text(
            json!({"type":"hello","token":token}).to_string(),
        ))
        .unwrap();
    let mut changed = false;
    for _ in 0..10 {
        if let Message::Text(t) = socket.read().unwrap() {
            let v: Value = serde_json::from_str(&t).unwrap();
            if v["type"] != "connect_snapshot" {
                continue;
            }
            assert_eq!(v["loaded"], false);
            assert_eq!(v["capabilities"]["firmware"], true);
            if v["board"] == "blue-pill" {
                changed = true;
                break;
            }
            socket
                .send(Message::text(
                    json!({"type":"init","id":1,"board":"blue-pill","epoch":v["epoch"]})
                        .to_string(),
                ))
                .unwrap();
        }
    }
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(changed)
}
