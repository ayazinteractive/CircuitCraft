//! Bridge to the running app: loopback TCP, one JSON value per line. The first line is the token.
//! The app runs the commands through its own permission gate; this module only carries them.
use crate::{Host, MAX_MESSAGE, Outcome};
use cc_engine::CommandError;
use serde_json::{Value, json};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

/// Environment variable that carries the token, so it never shows on the command line.
pub const TOKEN_ENV: &str = "CIRCUITCRAFT_TOKEN";

fn fault(code: &str, message: impl Into<String>) -> CommandError {
    CommandError {
        code: code.into(),
        message: message.into(),
        field: None,
    }
}
fn read_line(r: &mut impl BufRead) -> io::Result<Option<Value>> {
    let mut buf = Vec::new();
    if r.by_ref()
        .take(MAX_MESSAGE as u64)
        .read_until(b'\n', &mut buf)?
        == 0
    {
        return Ok(None);
    }
    if buf.last() != Some(&b'\n') {
        return Err(io::Error::other("message is too long or incomplete"));
    }
    serde_json::from_slice(&buf)
        .map(Some)
        .map_err(io::Error::other)
}

/// Work the agent asks the app to do. If dropped without an answer, the agent gets an error.
pub struct Request {
    pub commands: Vec<(String, Value)>,
    pub batch: bool,
    reply: Sender<Outcome<Vec<Value>>>,
}
impl Request {
    pub fn answer(self, r: Outcome<Vec<Value>>) {
        let _ = self.reply.send(r);
    }
    pub fn refuse(self, why: &str) {
        self.answer(Err(fault("refused", why)));
    }
}

pub struct Server {
    addr: SocketAddr,
    token: String,
    requests: Receiver<Request>,
    stop: Arc<AtomicBool>,
}
impl Server {
    /// `wake` is called when a new request arrives.
    pub fn start(wake: impl Fn() + Send + Sync + 'static) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let addr = listener.local_addr()?;
        let token = uuid::Uuid::new_v4().simple().to_string();
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, requests) = channel();
        let (key, halt, wake) = (token.clone(), stop.clone(), Arc::new(wake));
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                if halt.load(Ordering::Relaxed) {
                    return;
                }
                let Ok(stream) = stream else { continue };
                let (key, tx, wake) = (key.clone(), tx.clone(), wake.clone());
                std::thread::spawn(move || {
                    let _ = serve(stream, &key, &tx, &*wake);
                });
            }
        });
        Ok(Server {
            addr,
            token,
            requests,
            stop,
        })
    }
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }
    pub fn token(&self) -> &str {
        &self.token
    }
    pub fn try_recv(&self) -> Option<Request> {
        self.requests.try_recv().ok()
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // Wakes accept so the listener thread can exit.
        let _ = TcpStream::connect_timeout(&self.addr, Duration::from_millis(200));
    }
}

fn serve(stream: TcpStream, token: &str, tx: &Sender<Request>, wake: &dyn Fn()) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut out = stream.try_clone()?;
    let mut input = BufReader::new(stream);
    // Only one short line is read before the token is verified.
    let mut first = Vec::new();
    input.by_ref().take(256).read_until(b'\n', &mut first)?;
    let sent: Value = serde_json::from_slice(&first).unwrap_or_default();
    let sent = sent["token"].as_str().unwrap_or_default().as_bytes();
    let diff = sent
        .iter()
        .zip(token.as_bytes())
        .fold(0, |d, (a, b)| d | (a ^ b));
    if sent.len() != token.len() || diff != 0 {
        return Ok(());
    }
    writeln!(out, "{}", json!({"ok": true}))?;
    input.get_ref().set_read_timeout(None)?;
    while let Some(v) = read_line(&mut input)? {
        let result = serde_json::from_value(v["commands"].clone())
            .map_err(|e| fault("invalid_params", e.to_string()))
            .and_then(|commands| {
                let (reply, answer) = channel();
                let batch = v["batch"] == true;
                let closed = || fault("closed", "The app dropped the request without answering; check that it is still open and try again");
                tx.send(Request {
                    commands,
                    batch,
                    reply,
                })
                .map_err(|_| closed())?;
                wake();
                answer.recv().map_err(|_| closed())?
            });
        let line = match result {
            Ok(v) => json!({"ok": v}),
            Err(e) => json!({"error": {"code": e.code, "message": e.message, "field": e.field}}),
        };
        writeln!(out, "{line}")?;
    }
    Ok(())
}

/// The side that sends commands to the running app.
pub struct Remote {
    input: BufReader<TcpStream>,
    out: TcpStream,
}
impl Remote {
    pub fn connect(addr: &str, token: &str) -> Result<Self, String> {
        let addr: SocketAddr = addr.parse().map_err(|_| {
            format!("Invalid address: {addr}. Use IP:PORT, for example 127.0.0.1:5000")
        })?;
        if !addr.ip().is_loopback() {
            return Err("Only an app on this computer can be reached; use a loopback address such as 127.0.0.1".into());
        }
        let open = || -> io::Result<Self> {
            let mut out = TcpStream::connect_timeout(&addr, Duration::from_secs(5))?;
            writeln!(out, "{}", json!({"token": token}))?;
            let mut input = BufReader::new(out.try_clone()?);
            match read_line(&mut input)? {
                Some(v) if v["ok"] == true => Ok(Remote { input, out }),
                _ => Err(io::Error::other("the app rejected the token")),
            }
        };
        open().map_err(|e| format!("Could not connect to CircuitCraft: {e}. Check that the app is open and the address and token are current"))
    }
    fn send(&mut self, cmds: &[(String, Value)], batch: bool) -> Outcome<Vec<Value>> {
        let mut ask = || -> io::Result<Value> {
            writeln!(self.out, "{}", json!({"commands": cmds, "batch": batch}))?;
            read_line(&mut self.input)?.ok_or_else(|| {
                io::Error::other("the app closed the connection; reopen it and reconnect")
            })
        };
        let mut v = ask().map_err(|e| fault("disconnected", e.to_string()))?;
        if let Value::Array(a) = v["ok"].take() {
            return Ok(a);
        }
        let text = |k: &str| v["error"][k].as_str().map(str::to_owned);
        Err(CommandError {
            code: text("code").unwrap_or_else(|| "failed".into()),
            message: text("message").unwrap_or_default(),
            field: text("field"),
        })
    }
}
impl Host for Remote {
    fn execute(&mut self, id: &str, params: &Value) -> Outcome<Value> {
        let mut r = self.send(&[(id.into(), params.clone())], false)?;
        r.pop()
            .ok_or_else(|| fault("failed", "The app returned an empty answer; try again"))
    }
    fn batch(&mut self, cmds: &[(String, Value)]) -> Outcome<Vec<Value>> {
        self.send(cmds, true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn carries_commands_only_with_the_token() {
        let server = Server::start(|| {}).unwrap();
        let addr = server.addr().to_string();
        assert!(Remote::connect(&addr, "wrong").is_err());
        assert!(Remote::connect("10.0.0.1:80", server.token()).is_err());
        let token = server.token().to_owned();
        let agent = std::thread::spawn(move || {
            let mut r = Remote::connect(&addr, &token).unwrap();
            let ok = r.execute("net.list", &json!({}));
            let no = r.batch(&[("project.new".into(), json!({}))]);
            // Must not hang when a request is dropped.
            (ok, no, r.execute("net.list", &json!({})))
        });
        let next = || loop {
            if let Some(r) = server.try_recv() {
                return r;
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        let r = next();
        assert_eq!((r.commands[0].0.as_str(), r.batch), ("net.list", false));
        r.answer(Ok(vec![json!(7)]));
        let r = next();
        assert!(r.batch);
        r.refuse("no");
        drop(next());
        let (ok, no, closed) = agent.join().unwrap();
        assert_eq!(ok, Ok(json!(7)));
        assert_eq!(no.unwrap_err().code, "refused");
        assert_eq!(closed.unwrap_err().code, "closed");
    }
}
