//! Bridge to the running app: loopback TCP, one JSON value per line. The first line is the token.
//! The app runs the commands through its own permission gate; this module only carries them.
use crate::{Host, MAX_MESSAGE, Outcome};
use cc_engine::CommandError;
use cc_model::Cancel;
use serde_json::{Value, json};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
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
    /// Cancelled when the agent no longer wants the answer or is gone.
    pub cancel: Cancel,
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
        if v["cancel"] == true {
            // It crossed with the answer.
            continue;
        }
        let result = serde_json::from_value(v["commands"].clone())
            .map_err(|e| fault("invalid_params", e.to_string()))
            .and_then(|commands| {
                let (reply, answer) = channel();
                let batch = v["batch"] == true;
                let closed = || fault("closed", "The app dropped the request without answering; check that it is still open and try again");
                let cancel = Cancel::default();
                let request = Request {
                    commands,
                    batch,
                    cancel: cancel.clone(),
                    reply,
                };
                tx.send(request).map_err(|_| closed())?;
                wake();
                loop {
                    match answer.recv_timeout(Duration::from_millis(20)) {
                        Ok(r) => return r,
                        Err(RecvTimeoutError::Disconnected) => return Err(closed()),
                        Err(RecvTimeoutError::Timeout) => {
                            if !cancel.is_cancelled() && unwanted(&mut input) {
                                cancel.cancel();
                                wake();
                            }
                        }
                    }
                }
            });
        let line = match result {
            Ok(v) => json!({"ok": v}),
            Err(e) => json!({"error": {"code": e.code, "message": e.message, "field": e.field}}),
        };
        writeln!(out, "{line}")?;
    }
    Ok(())
}

/// Did the agent cancel the call that runs, or go away? Never waits.
fn unwanted(input: &mut BufReader<TcpStream>) -> bool {
    if input.buffer().is_empty() {
        let stream = input.get_ref();
        let quiet = stream
            .set_nonblocking(true)
            .and_then(|()| stream.peek(&mut [0]));
        let _ = stream.set_nonblocking(false);
        match quiet {
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return false,
            Ok(1..) => {}
            _ => return true,
        }
    }
    // The only thing an agent says while it waits.
    !matches!(read_line(input), Ok(Some(v)) if v["cancel"] != true)
}

/// The side that sends commands to the running app.
pub struct Remote {
    input: BufReader<TcpStream>,
    out: TcpStream,
    cancel: Cancel,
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
                Some(v) if v["ok"] == true => Ok(Remote {
                    input,
                    out,
                    cancel: Cancel::default(),
                }),
                _ => Err(io::Error::other("the app rejected the token")),
            }
        };
        open().map_err(|e| format!("Could not connect to CircuitCraft: {e}. Check that the app is open and the address and token are current"))
    }
    /// The next line from the app. Passes a cancellation on and still waits, for the app always answers.
    fn wait(&mut self) -> io::Result<Value> {
        let mut told = false;
        let mut buf = Vec::new();
        // On the handle that is read: Windows does not share this with its copy.
        let timeout = Some(Duration::from_millis(50));
        self.input.get_ref().set_read_timeout(timeout)?;
        loop {
            let room = (MAX_MESSAGE.saturating_sub(buf.len())) as u64;
            let got = self.input.by_ref().take(room).read_until(b'\n', &mut buf);
            match got {
                Ok(_) if buf.last() == Some(&b'\n') => {
                    return serde_json::from_slice(&buf).map_err(io::Error::other);
                }
                Ok(_) => {
                    return Err(io::Error::other(
                        "the app closed the connection; reopen it and reconnect",
                    ));
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) => {}
                Err(e) => return Err(e),
            }
            if !told && self.cancel.is_cancelled() {
                writeln!(self.out, "{}", json!({"cancel": true}))?;
                told = true;
            }
        }
    }
    fn send(&mut self, cmds: &[(String, Value)], batch: bool) -> Outcome<Vec<Value>> {
        let mut ask = || -> io::Result<Value> {
            writeln!(self.out, "{}", json!({"commands": cmds, "batch": batch}))?;
            self.wait()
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
    fn stop_with(&mut self, cancel: Cancel) {
        self.cancel = cancel;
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
    fn next(server: &Server) -> Request {
        loop {
            if let Some(r) = server.try_recv() {
                return r;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    fn gone(r: &Request) {
        let began = std::time::Instant::now();
        while !r.cancel.is_cancelled() {
            assert!(began.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    #[test]
    fn a_call_ends_with_whoever_asked_for_it() {
        let server = Server::start(|| {}).unwrap();
        let (addr, token) = (server.addr().to_string(), server.token().to_owned());
        let mut r = Remote::connect(&addr, &token).unwrap();
        let cancel = Cancel::default();
        r.stop_with(cancel.clone());
        let agent = std::thread::spawn(move || {
            let first = r.execute("route.auto", &json!({}));
            r.stop_with(Cancel::default());
            // The connection is still in step after a cancellation.
            (first, r.execute("net.list", &json!({})))
        });
        let job = next(&server);
        assert!(!job.cancel.is_cancelled());
        cancel.cancel();
        gone(&job);
        job.answer(Err(fault("cancelled", "Cancelled")));
        let job = next(&server);
        std::thread::sleep(Duration::from_millis(60));
        assert!(!job.cancel.is_cancelled());
        job.answer(Ok(vec![json!(1)]));
        let (first, second) = agent.join().unwrap();
        assert_eq!(first.unwrap_err().code, "cancelled");
        assert_eq!(second, Ok(json!(1)));
        // An agent that is killed in the middle of a call.
        let mut raw = TcpStream::connect(&addr).unwrap();
        writeln!(
            raw,
            "{}\n{}",
            json!({"token": token}),
            json!({"commands": [["route.auto", {}]]})
        )
        .unwrap();
        let job = next(&server);
        drop(raw);
        gone(&job);
    }
    #[test]
    fn several_agents_get_their_own_answers() {
        let server = Server::start(|| {}).unwrap();
        let (addr, token) = (server.addr().to_string(), server.token().to_owned());
        // One that never says anything does not hold up the others.
        let _silent = TcpStream::connect(&addr).unwrap();
        let agents: Vec<_> = (0..8)
            .map(|n| {
                let (addr, token) = (addr.clone(), token.clone());
                std::thread::spawn(move || {
                    let mut r = Remote::connect(&addr, &token).unwrap();
                    (0..50).all(|i| {
                        let v = json!({"n": n, "i": i});
                        r.execute("x", &v) == Ok(v)
                    })
                })
            })
            .collect();
        for _ in 0..400 {
            let r = next(&server);
            let v = r.commands[0].1.clone();
            r.answer(Ok(vec![v]));
        }
        assert!(agents.into_iter().all(|a| a.join().unwrap()));
        // After the app is gone, a call fails at once instead of waiting.
        let mut late = Remote::connect(&addr, &token).unwrap();
        drop(server);
        assert_eq!(late.execute("x", &json!({})).unwrap_err().code, "closed");
        assert!(Remote::connect(&addr, &token).is_err());
    }
}
