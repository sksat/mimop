use std::{
    io::{BufRead, BufReader},
    path::Path,
    process::{Child, Command, Stdio},
};
pub struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
pub fn start(path: &Path, board: &str) -> (Server, String) {
    start_transport(path, board, false)
}
pub fn start_transport(path: &Path, board: &str, glasgow: bool) -> (Server, String) {
    let mut server = Server(
        Command::new(env!("CARGO_BIN_EXE_mimop"))
            .arg("run")
            .arg(path)
            .args(
                (!board.contains("nrf52840"))
                    .then_some(["--mmio", "lenient"])
                    .into_iter()
                    .flatten(),
            )
            .args([
                "--board",
                board,
                if glasgow { "--probe-port" } else { "--bmp" },
                "0",
            ])
            .args((!glasgow).then_some("--bmp-keep-alive"))
            .args(["--verbose"])
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut lines = BufReader::new(server.0.stderr.take().unwrap())
        .lines()
        .map_while(Result::ok);
    let addr = lines
        .find_map(|l| {
            l.strip_prefix(if glasgow {
                "Glasgow: waiting for connection on "
            } else {
                "BMP: waiting for connection on "
            })
            .map(|s| s.trim_end_matches('.').to_owned())
        })
        .expect("BMP listener");
    std::thread::spawn(move || {
        for l in lines {
            eprintln!("{l}")
        }
    });
    (
        server,
        if glasgow {
            format!("20b7:9db1:tcp:{addr}")
        } else {
            format!("1d50:6018:{addr}")
        },
    )
}
