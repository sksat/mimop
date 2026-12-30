// Run explicitly on a host that permits loopback sockets.
use std::{
    io::{BufRead, BufReader},
    process::{Command, Stdio},
};
/// Runs with and without a browser and checks that stdout is the same.
/// Returns stdout and what the browser got.
fn run_in_browser(extra: &[&str]) -> [Vec<u8>; 2] {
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
        c.arg("run")
            .arg(&path)
            .args(["--timeout", "500000tick"])
            .args(extra);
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
    let mut seen = Vec::new();
    while seen.is_empty() {
        match socket.read().unwrap() {
            Message::Binary(b) => seen = b.to_vec(),
            Message::Text(t) => assert!(t.contains("connect_snapshot"), "{t}"),
            _ => {}
        }
    }
    drop(socket);
    let output = child.wait_with_output().unwrap();
    assert_eq!(plain.status, output.status);
    assert_eq!(plain.stdout, output.stdout);
    [output.stdout, seen]
}

#[test]
#[ignore = "requires TCP"]
fn web_preserves_output_and_authenticates() {
    let [stdout, seen] = run_in_browser(&[]);
    assert!(contains(&seen, stdout.trim_ascii_end()));
}

#[test]
#[ignore = "requires TCP"]
fn a_browser_shows_the_output_of_a_uart_with_a_peer() {
    let [printed, _] = run_in_browser(&[]);
    let [stdout, seen] = run_in_browser(&["--uart", "0=tcp:0,nowait"]);
    assert!(contains(&seen, printed.trim_ascii_end()));
    assert!(!contains(&stdout, printed.trim_ascii_end()));
}

fn contains(all: &[u8], part: &[u8]) -> bool {
    assert!(!part.is_empty());
    all.windows(part.len()).any(|w| w == part)
}
