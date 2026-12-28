use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

pub struct Server {
    pub port: u16,
    lines: Arc<Mutex<Vec<String>>>,
}

impl Server {
    /// Start a server on a loopback port of the operating system's
    /// choosing, answering `query-status` with each of `statuses` in turn
    /// and repeating the last one after that.
    pub fn start(statuses: &[&str]) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind a loopback port");
        let port = listener.local_addr().expect("the bound address").port();
        let lines = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&lines);
        let statuses: Vec<String> = statuses.iter().map(|s| (*s).to_owned()).collect();
        std::thread::spawn(move || {
            let Ok((stream, _)) = listener.accept() else {
                return;
            };
            let mut writer = stream.try_clone().expect("clone the accepted socket");
            let mut reader = BufReader::new(stream);
            if writer
                .write_all(b"{\"QMP\": {\"version\": {}, \"capabilities\": []}}\n")
                .is_err()
            {
                return;
            }
            let mut asked = 0;
            loop {
                let mut line = String::new();
                match reader.read_line(&mut line) {
                    Ok(0) | Err(_) => return,
                    Ok(_) => {}
                }
                recorded
                    .lock()
                    .expect("the recording lock")
                    .push(line.trim().to_owned());
                let answer = if line.contains("query-status") {
                    let status = statuses
                        .get(asked)
                        .or_else(|| statuses.last())
                        .cloned()
                        .unwrap_or_else(|| "running".to_owned());
                    asked += 1;
                    format!(
                        "{{\"return\": {{\"status\": \"{status}\", \"running\": {}}}}}\n",
                        status == "running"
                    )
                } else if line.contains("info registers") {
                    "{\"return\": \"CPU#0 RAX=0000000080000000 \
                     RIP=00000000fffd3da2 RFL=00000086\"}\n"
                        .to_owned()
                } else {
                    "{\"return\": {}}\n".to_owned()
                };
                if writer.write_all(answer.as_bytes()).is_err() {
                    return;
                }
                if line.contains("\"quit\"") {
                    return;
                }
            }
        });
        Self { port, lines }
    }

    /// Every line the client sent, in order.
    pub fn received(&self) -> Vec<String> {
        self.lines.lock().expect("the recording lock").clone()
    }
}
