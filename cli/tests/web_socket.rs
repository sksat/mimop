// Run explicitly on a host that permits loopback sockets.
use std::{
    io::{BufRead, BufReader},
    process::{Command, Stdio},
};
#[test]
#[ignore = "requires TCP"]
fn web_preserves_output_and_authenticates() {
    let elf =
        mimop_testkit::firmware::build_c(env!("CARGO_MANIFEST_DIR"), "uart_dual_echo").unwrap();
    let dir = mimop_testkit::scratch::ScratchDir::new("web-socket");
    let path = dir.join("echo.elf");
    let root = dir.join("ui");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(root.join("index.html"), "test").unwrap();
    std::fs::write(&path, elf).unwrap();
    let command = || {
        let mut c = Command::new(env!("CARGO_BIN_EXE_mimop"));
        c.arg("run").arg(&path).args(["--timeout", "500000tick"]);
        c
    };
    let plain = command().output().unwrap();
    assert!(plain.status.success());
    let web = || {
        let mut c = command();
        c.args(["--web", "--web-root"]).arg(&root);
        c
    };
    let mut child = web()
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stderr = BufReader::new(child.stderr.take().unwrap());
    let line = std::io::Read::by_ref(&mut stderr)
        .lines()
        .map(Result::unwrap)
        .find(|l| l.starts_with("Open "))
        .unwrap();
    // The page can be opened after a short run.
    assert!(
        std::io::Read::by_ref(&mut stderr)
            .lines()
            .map(Result::unwrap)
            .any(|l| l.contains("Waiting for a browser client"))
    );
    let (addr, token) = line[12..].split_once("/#token=").unwrap();
    use tungstenite::{Message, client::IntoClientRequest};
    let mut req = format!("ws://{addr}/ws").into_client_request().unwrap();
    req.headers_mut()
        .insert("Origin", format!("http://{addr}").parse().unwrap());
    let (mut socket, _) = tungstenite::connect(req).unwrap();
    socket
        .send(Message::text(
            serde_json::json!({"type":"hello","token":token}).to_string(),
        ))
        .unwrap();
    loop {
        if let Message::Text(t) = socket.read().unwrap() {
            assert!(t.contains("connect_snapshot"));
            break;
        }
    }
    drop(socket);
    let output = child.wait_with_output().unwrap();
    assert_eq!(plain.status, output.status);
    assert_eq!(plain.stdout, output.stdout);
}
