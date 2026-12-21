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
    let mut server = Server(
        Command::new(env!("CARGO_BIN_EXE_essiun"))
            .arg("run")
            .arg(path)
            .args([
                "--board",
                board,
                "--mmio",
                "lenient",
                "--bmp",
                "0",
                "--bmp-keep-alive",
            ])
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut lines = BufReader::new(server.0.stderr.take().unwrap())
        .lines()
        .map_while(Result::ok);
    let addr = lines
        .find_map(|l| {
            l.strip_prefix("BMP: waiting for connection on ")
                .map(|s| s.trim_end_matches('.').to_owned())
        })
        .expect("BMP listener");
    std::thread::spawn(move || {
        for l in lines {
            eprintln!("{l}")
        }
    });
    (server, format!("1d50:6018:{addr}"))
}
