//! Requests to a service. Every one runs on a thread of its own, so that a stop does not wait for the network.
use cc_model::Cancel;
use serde_json::Value;
use std::io::{BufRead, BufReader, Read};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::Duration;

/// The longest line of a stream, and the longest answer that is not a stream.
const LONGEST: u64 = 32 * 1024 * 1024;
const TRIES: u32 = 4;
pub const STOPPED: &str = "stopped";

#[derive(Debug, PartialEq)]
pub enum Failure {
    /// The service does not accept the key.
    Key(String),
    Other(String),
}
pub type Headers = Vec<(&'static str, String)>;

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        // A redirect would take the key to another host.
        .max_redirects(0)
        .timeout_connect(Some(Duration::from_secs(20)))
        // A model may think for minutes before it says something.
        .timeout_per_read(Some(Duration::from_secs(600)))
        .user_agent("CircuitCraft")
        .build()
        .into()
}
/// What went wrong, in the words of the service.
fn explain(status: u16, body: &str) -> Failure {
    let v: Value = serde_json::from_str(body).unwrap_or_default();
    // Some services answer with a list.
    let v = v.get(0).unwrap_or(&v);
    let said = [&v["error"]["message"], &v["message"], &v["error"]];
    let said = said.iter().find_map(|v| v.as_str()).unwrap_or_default();
    let said: String = said.chars().take(600).collect();
    let why = match status {
        401 | 403 => "The service does not accept the key",
        402 => "The account has no credit",
        404 => "The service does not know this address or model",
        413 => "The conversation became too large. Start a new one",
        429 => "Too many requests, or the limit of the account is reached",
        500.. => "The service has a problem. Try again later",
        300..=399 => "The address leads to another one. Enter the final address",
        _ => "The service refused the request",
    };
    let text = if said.is_empty() {
        format!("{why} (HTTP {status}).")
    } else {
        format!("{why} (HTTP {status}): {said}")
    };
    // Some services call a wrong key a bad request.
    if status == 401 || (status == 400 && said.to_lowercase().contains("api key")) {
        Failure::Key(text)
    } else {
        Failure::Other(text)
    }
}
/// Waits for what `rx` brings, unless the user stops.
fn wait<T>(rx: &Receiver<T>, stop: &Cancel) -> Result<Option<T>, Failure> {
    loop {
        if stop.is_cancelled() {
            return Err(Failure::Other(STOPPED.into()));
        }
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(x) => return Ok(Some(x)),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Ok(None),
        }
    }
}
fn pause(seconds: u64, stop: &Cancel) -> Result<(), Failure> {
    let (_keep, rx) = channel::<()>();
    let until = std::time::Instant::now() + Duration::from_secs(seconds);
    while std::time::Instant::now() < until {
        if stop.is_cancelled() {
            return Err(Failure::Other(STOPPED.into()));
        }
        let _ = rx.recv_timeout(Duration::from_millis(50));
    }
    Ok(())
}
type Answer = Result<ureq::http::Response<ureq::Body>, ureq::Error>;
/// Sends the request, again if the service is busy, and returns an answer that is a success.
fn open(
    url: &str,
    headers: &Headers,
    body: Option<&str>,
    stop: &Cancel,
) -> Result<ureq::Body, Failure> {
    let mut tries = 1;
    loop {
        let (url_, headers, body) = (url.to_owned(), headers.clone(), body.map(str::to_owned));
        let (tx, rx) = channel::<Answer>();
        std::thread::spawn(move || {
            let sent = match body {
                Some(body) => {
                    let r = agent()
                        .post(&url_)
                        .header("content-type", "application/json");
                    headers
                        .iter()
                        .fold(r, |r, h| r.header(h.0, &h.1))
                        .send(body)
                }
                None => {
                    let r = agent().get(&url_);
                    headers.iter().fold(r, |r, h| r.header(h.0, &h.1)).call()
                }
            };
            let _ = tx.send(sent);
        });
        let gone = || Failure::Other("The request ended without an answer. Try again.".into());
        let (status, after, why) = match wait(&rx, stop)?.ok_or_else(gone)? {
            Ok(mut r) => {
                let status = r.status().as_u16();
                if (200..300).contains(&status) {
                    return Ok(r.into_body());
                }
                let after = r.headers().get("retry-after");
                let after = after.and_then(|v| v.to_str().ok()?.parse::<u64>().ok());
                let mut text = String::new();
                let _ = r
                    .body_mut()
                    .as_reader()
                    .take(65536)
                    .read_to_string(&mut text);
                (status, after, explain(status, &text))
            }
            Err(e) => {
                let why = format!("Could not reach {url}: {e}");
                (599, None, Failure::Other(why))
            }
        };
        // Waiting does not help if the service asks for more than a short break.
        let wait = after.unwrap_or(1 << tries);
        if !(status == 429 || status >= 500)
            || tries == TRIES
            || wait > 30
            || (status == 599 && tries > 1)
        {
            return Err(why);
        }
        pause(wait, stop)?;
        tries += 1;
    }
}
pub fn get(url: &str, headers: &Headers, stop: &Cancel) -> Result<Value, Failure> {
    let mut body = open(url, headers, None, stop)?;
    let mut text = String::new();
    let read = body.as_reader().take(LONGEST).read_to_string(&mut text);
    read.map_err(|e| Failure::Other(format!("The answer broke off: {e}")))?;
    serde_json::from_str(&text)
        .map_err(|_| Failure::Other(format!("{url} did not answer like a model service.")))
}
/// Sends `body` and hands over each event of the stream that comes back, until `each` has seen the last one.
pub fn stream(
    url: &str,
    headers: &Headers,
    body: &Value,
    stop: &Cancel,
    mut each: impl FnMut(&Value) -> Result<bool, Failure>,
) -> Result<(), Failure> {
    let body = open(url, headers, Some(&body.to_string()), stop)?;
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let mut input = BufReader::new(body.into_reader());
        loop {
            let mut line = Vec::new();
            let got = input.by_ref().take(LONGEST).read_until(b'\n', &mut line);
            let line = match got {
                Ok(0) => return,
                Ok(_) => Ok(String::from_utf8_lossy(&line).into_owned()),
                Err(e) => Err(e.to_string()),
            };
            let last = line.is_err();
            // Nobody listens after a stop, which also ends the connection.
            if tx.send(line).is_err() || last {
                return;
            }
        }
    });
    while let Some(line) = wait(&rx, stop)? {
        let line = line.map_err(|e| Failure::Other(format!("The answer broke off: {e}")))?;
        let Some(data) = line.trim().strip_prefix("data:") else {
            continue;
        };
        if let Ok(v) = serde_json::from_str(data.trim())
            && each(&v)?
        {
            break;
        }
    }
    Ok(())
}
