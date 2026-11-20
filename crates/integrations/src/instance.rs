//! One running ClassPing per user, and a way to hand it a message.
//!
//! The first launch listens on a loopback port and records the port with a
//! random token in the app-data folder. A later launch (a second double-click,
//! or the OS opening a `classping-native://` link) reads that record, sends
//! its message to the running app and exits. The token means a stray process
//! that happens to reuse the port can't be mistaken for ClassPing, and a
//! message without it is ignored. A record whose app is gone is simply
//! replaced. Only std networking, so it behaves the same on both OSes.

use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

const RECORD: &str = "instance";
const TIMEOUT: Duration = Duration::from_millis(800);
/// Longest message accepted: a deep link plus its token, with room to spare.
const MAX_LINE: u64 = 8 * 1024;

/// What a later launch asks the running app to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Message {
    /// Bring the window forward.
    Show,
    /// Handle a deep link (phase 4c), then bring the window forward.
    Open(String),
}

impl Message {
    pub fn encode(&self) -> String {
        match self {
            Self::Show => "show".into(),
            Self::Open(url) => format!("open {url}"),
        }
    }

    pub fn decode(line: &str) -> Option<Self> {
        match line.trim_end_matches(['\r', '\n']) {
            "show" => Some(Self::Show),
            other => {
                let url = other.strip_prefix("open ")?;
                (!url.is_empty() && !url.contains(['\r', '\n'])).then(|| Self::Open(url.into()))
            }
        }
    }
}

/// The outcome of starting up.
#[derive(Debug)]
pub enum Claim {
    /// This is the only copy: serve messages from later launches.
    Primary(Primary),
    /// Another copy is running and has the message: exit now.
    Forwarded,
}

#[derive(Debug)]
pub struct Primary {
    listener: TcpListener,
    token: String,
    record: PathBuf,
}

fn new_token() -> std::io::Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| std::io::Error::other(e.to_string()))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// `port token`, as written to the record.
fn parse_record(raw: &str) -> Option<(u16, String)> {
    let (port, token) = raw.trim().split_once(' ')?;
    let token = token.trim();
    (token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| Some((port.parse().ok()?, token.to_owned())))
        .flatten()
}

/// Hand `message` to a running copy. `true` only when it said it took it.
fn forward(port: u16, token: &str, message: &Message) -> bool {
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let Ok(mut stream) = TcpStream::connect_timeout(&address, TIMEOUT) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(TIMEOUT));
    let _ = stream.set_write_timeout(Some(TIMEOUT));
    if writeln!(stream, "{token}\n{}", message.encode()).is_err() {
        return false;
    }
    let mut reply = String::new();
    BufReader::new(stream.take_limit()).read_line(&mut reply).is_ok() && reply.trim() == "ok"
}

trait TakeLimit {
    fn take_limit(self) -> std::io::Take<TcpStream>;
}

impl TakeLimit for TcpStream {
    fn take_limit(self) -> std::io::Take<TcpStream> {
        std::io::Read::take(self, MAX_LINE)
    }
}

/// Become the running copy, or pass `message` to the one that already is.
pub fn claim(dir: &Path, message: &Message) -> std::io::Result<Claim> {
    let record = dir.join(RECORD);
    if let Some((port, token)) = std::fs::read_to_string(&record)
        .ok()
        .as_deref()
        .and_then(parse_record)
        && forward(port, &token, message)
    {
        return Ok(Claim::Forwarded);
    }
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let token = new_token()?;
    let port = listener.local_addr()?.port();
    // Written aside and renamed, so a launch never reads half a record.
    std::fs::create_dir_all(dir)?;
    let scratch = dir.join(format!("{RECORD}.{}", std::process::id()));
    std::fs::write(&scratch, format!("{port} {token}\n"))?;
    std::fs::rename(&scratch, &record)?;
    Ok(Claim::Primary(Primary {
        listener,
        token,
        record,
    }))
}

fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn handle(stream: TcpStream, token: &str) -> Option<Message> {
    let _ = stream.set_read_timeout(Some(TIMEOUT));
    let mut reader = BufReader::new(stream.try_clone().ok()?.take_limit());
    let (mut sent_token, mut line) = (String::new(), String::new());
    reader.read_line(&mut sent_token).ok()?;
    reader.read_line(&mut line).ok()?;
    if !same(sent_token.trim(), token) {
        return None;
    }
    let message = Message::decode(&line)?;
    let _ = writeln!(&stream, "ok");
    Some(message)
}

impl Primary {
    /// Serve later launches on a background thread for the life of the app.
    /// `on_message` runs on that thread; post to the UI from there.
    pub fn serve(self, on_message: impl Fn(Message) + Send + 'static) {
        let Self { listener, token, .. } = self;
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                if let Some(message) = handle(stream, &token) {
                    on_message(message);
                }
            }
        });
    }

    /// Where the record lives, for tests and diagnostics.
    pub fn record(&self) -> &Path {
        &self.record
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("classping-instance-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn messages_round_trip_and_junk_is_refused() {
        for m in [
            Message::Show,
            Message::Open("classping-native://auth?ticket=a&state=b".into()),
        ] {
            assert_eq!(Message::decode(&m.encode()), Some(m));
        }
        assert_eq!(Message::decode("open "), None);
        assert_eq!(Message::decode("launch rockets"), None);
        assert_eq!(parse_record("1234 abc"), None);
        assert_eq!(
            parse_record(&format!("1234 {}", "a".repeat(64))),
            Some((1234, "a".repeat(64)))
        );
    }

    #[test]
    fn a_second_launch_hands_its_message_to_the_first() {
        let dir = scratch("pair");
        let Claim::Primary(first) = claim(&dir, &Message::Show).unwrap() else {
            panic!("the first launch must be primary");
        };
        let (tx, rx) = mpsc::channel();
        first.serve(move |m| {
            let _ = tx.send(m);
        });
        let link = Message::Open("classping-native://auth?ticket=t&state=s".into());
        assert!(matches!(claim(&dir, &link).unwrap(), Claim::Forwarded));
        assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap(), link);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_stale_record_or_wrong_token_is_replaced_not_trusted() {
        let dir = scratch("stale");
        std::fs::create_dir_all(&dir).unwrap();
        // A port nothing listens on: the dead app's leftover record.
        let dead = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = dead.local_addr().unwrap().port();
        drop(dead);
        std::fs::write(dir.join(RECORD), format!("{port} {}", "b".repeat(64))).unwrap();
        let Claim::Primary(primary) = claim(&dir, &Message::Show).unwrap() else {
            panic!("a dead record must not stop the app starting");
        };
        let (_, token) = parse_record(&std::fs::read_to_string(primary.record()).unwrap()).unwrap();
        assert_ne!(token, "b".repeat(64));
        // Something listening without the token gets no message through.
        let port = primary.listener.local_addr().unwrap().port();
        let (tx, rx) = mpsc::channel();
        primary.serve(move |m| {
            let _ = tx.send(m);
        });
        assert!(!forward(port, &"c".repeat(64), &Message::Show));
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
