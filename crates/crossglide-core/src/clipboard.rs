use std::io::{self, Read, Write};
use std::sync::Arc;

use crate::crypto::{self, CryptoError, Initiator, PROTOCOL_VERSION, Psk, StreamKeys};

pub const MAX_TEXT_BYTES: usize = 8 * 1024 * 1024;

const CHUNK_BYTES: usize = 32 * 1024;
const MAX_HANDSHAKE_BYTES: usize = 1024;
const MAX_FRAME_BYTES: usize = CHUNK_BYTES + 64;
const FLAG_MORE: u8 = 0;
const FLAG_LAST: u8 = 1;
const FLAG_PING: u8 = 2;

pub trait Clipboard {
    fn take_change(&mut self) -> Option<String>;
    fn set(&mut self, text: &str);
}

#[derive(Debug, Default)]
pub struct Sync {
    shared: Option<String>,
}

impl Sync {
    pub fn outgoing(&mut self, clipboard: &mut dyn Clipboard) -> Option<String> {
        let text = clipboard.take_change()?;
        if text.is_empty() || text.len() > MAX_TEXT_BYTES || self.shared.as_deref() == Some(text.as_str()) {
            return None;
        }
        self.shared = Some(text.clone());
        Some(text)
    }

    pub fn incoming(&mut self, clipboard: &mut dyn Clipboard, text: String) {
        if self.shared.as_deref() != Some(text.as_str()) {
            clipboard.set(&text);
            self.shared = Some(text);
        }
    }
}

fn invalid(error: impl ToString) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error.to_string())
}

fn read_exact_vec(stream: &mut impl Read, len: usize) -> io::Result<Vec<u8>> {
    let mut buf = vec![0u8; len];
    stream.read_exact(&mut buf)?;
    Ok(buf)
}

fn read_handshake(stream: &mut impl Read) -> io::Result<Vec<u8>> {
    let mut len = [0u8; 2];
    stream.read_exact(&mut len)?;
    let len = usize::from(u16::from_le_bytes(len));
    if len > MAX_HANDSHAKE_BYTES {
        return Err(invalid("oversized handshake"));
    }
    read_exact_vec(stream, len)
}

fn write_handshake(stream: &mut impl Write, message: &[u8]) -> io::Result<()> {
    let len = u16::try_from(message.len()).map_err(invalid)?;
    stream.write_all(&len.to_le_bytes())?;
    stream.write_all(message)?;
    stream.flush()
}

pub fn connect(psk: &Psk, stream: &mut (impl Read + Write)) -> io::Result<Arc<StreamKeys>> {
    let (initiator, hello) = Initiator::start(psk, &[]).map_err(invalid)?;
    stream.write_all(&[PROTOCOL_VERSION])?;
    write_handshake(stream, &hello)?;
    let reply = read_handshake(stream)?;
    let (transport, _) = initiator.finish(&reply).map_err(invalid)?;
    Ok(Arc::new(transport.into_stream_keys()))
}

pub fn accept(psk: &Psk, stream: &mut (impl Read + Write)) -> io::Result<Arc<StreamKeys>> {
    let mut version = [0u8; 1];
    stream.read_exact(&mut version)?;
    if version != [PROTOCOL_VERSION] {
        return Err(invalid("unsupported protocol version"));
    }
    let hello = read_handshake(stream)?;
    let response = crypto::respond(psk, &hello, &[]).map_err(invalid)?;
    write_handshake(stream, &response.reply)?;
    Ok(Arc::new(response.transport.into_stream_keys()))
}

pub struct Sender<W> {
    keys: Arc<StreamKeys>,
    counter: u64,
    stream: W,
}

impl<W: Write> Sender<W> {
    pub fn new(keys: Arc<StreamKeys>, stream: W) -> Self {
        Self {
            keys,
            counter: 0,
            stream,
        }
    }

    fn frame(&mut self, flag: u8, body: &[u8]) -> io::Result<()> {
        let mut plaintext = Vec::with_capacity(body.len() + 1);
        plaintext.push(flag);
        plaintext.extend_from_slice(body);
        let ciphertext = self.keys.encrypt(self.counter, &plaintext).map_err(invalid)?;
        self.counter += 1;
        let len = u32::try_from(ciphertext.len()).map_err(invalid)?;
        self.stream.write_all(&len.to_le_bytes())?;
        self.stream.write_all(&ciphertext)
    }

    pub fn ping(&mut self) -> io::Result<()> {
        self.frame(FLAG_PING, &[])?;
        self.stream.flush()
    }

    pub fn text(&mut self, text: &str) -> io::Result<()> {
        if text.len() > MAX_TEXT_BYTES {
            return Err(invalid("clipboard text is too large"));
        }
        let mut chunks = text.as_bytes().chunks(CHUNK_BYTES).peekable();
        while let Some(chunk) = chunks.next() {
            self.frame(if chunks.peek().is_some() { FLAG_MORE } else { FLAG_LAST }, chunk)?;
        }
        self.stream.flush()
    }
}

pub struct Receiver<R> {
    keys: Arc<StreamKeys>,
    counter: u64,
    stream: R,
}

impl<R: Read> Receiver<R> {
    pub fn new(keys: Arc<StreamKeys>, stream: R) -> Self {
        Self {
            keys,
            counter: 0,
            stream,
        }
    }

    fn frame(&mut self) -> io::Result<Vec<u8>> {
        let mut len = [0u8; 4];
        self.stream.read_exact(&mut len)?;
        let len = u32::from_le_bytes(len) as usize;
        if len > MAX_FRAME_BYTES {
            return Err(invalid("oversized frame"));
        }
        let ciphertext = read_exact_vec(&mut self.stream, len)?;
        let plaintext = self
            .keys
            .decrypt(self.counter, &ciphertext)
            .map_err(|e: CryptoError| invalid(e))?;
        self.counter += 1;
        Ok(plaintext)
    }

    pub fn text(&mut self) -> io::Result<Option<String>> {
        let mut bytes = Vec::new();
        loop {
            let frame = self.frame()?;
            let (flag, body) = frame.split_first().ok_or_else(|| invalid("empty frame"))?;
            match *flag {
                FLAG_PING if bytes.is_empty() => return Ok(None),
                FLAG_MORE | FLAG_LAST => {
                    bytes.extend_from_slice(body);
                    if bytes.len() > MAX_TEXT_BYTES {
                        return Err(invalid("clipboard text is too large"));
                    }
                    if *flag == FLAG_LAST {
                        return String::from_utf8(bytes).map(Some).map_err(invalid);
                    }
                }
                _ => return Err(invalid("unexpected frame")),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{TcpListener, TcpStream};

    #[derive(Default)]
    struct Fake {
        content: String,
        pending: Option<String>,
        sets: usize,
    }

    impl Fake {
        fn copy(&mut self, text: &str) {
            self.content = text.to_owned();
            self.pending = Some(text.to_owned());
        }
    }

    impl Clipboard for Fake {
        fn take_change(&mut self) -> Option<String> {
            self.pending.take()
        }

        fn set(&mut self, text: &str) {
            self.content = text.to_owned();
            self.sets += 1;
        }
    }

    fn pair(
        host_psk: &Psk,
        agent_psk: &Psk,
    ) -> (
        io::Result<Arc<StreamKeys>>,
        io::Result<Arc<StreamKeys>>,
        TcpStream,
        TcpStream,
    ) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut agent = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (mut host, _) = listener.accept().unwrap();
        let host_psk = host_psk.clone();
        let accepting = std::thread::spawn(move || {
            let keys = accept(&host_psk, &mut host);
            if keys.is_err() {
                host.shutdown(std::net::Shutdown::Both).unwrap();
            }
            (keys, host)
        });
        let agent_keys = connect(agent_psk, &mut agent);
        let (host_keys, host) = accepting.join().unwrap();
        (host_keys, agent_keys, host, agent)
    }

    #[test]
    fn copies_propagate_once_and_never_echo() {
        let (mut mac, mut windows) = (Fake::default(), Fake::default());
        let (mut mac_sync, mut windows_sync) = (Sync::default(), Sync::default());
        assert_eq!(mac_sync.outgoing(&mut mac), None);

        mac.copy("hello");
        let sent = mac_sync.outgoing(&mut mac).unwrap();
        windows_sync.incoming(&mut windows, sent);
        assert_eq!((windows.content.as_str(), windows.sets), ("hello", 1));

        windows.copy("hello");
        assert_eq!(
            windows_sync.outgoing(&mut windows),
            None,
            "the applied text was echoed back"
        );
        mac.copy("hello");
        assert_eq!(mac_sync.outgoing(&mut mac), None, "an unchanged copy was sent again");

        windows.copy("from windows");
        let sent = windows_sync.outgoing(&mut windows).unwrap();
        mac_sync.incoming(&mut mac, sent.clone());
        mac_sync.incoming(&mut mac, sent);
        assert_eq!((mac.content.as_str(), mac.sets), ("from windows", 1));
    }

    #[test]
    fn empty_and_oversized_copies_stay_local() {
        let mut clipboard = Fake::default();
        let mut sync = Sync::default();
        clipboard.copy("");
        assert_eq!(sync.outgoing(&mut clipboard), None);
        clipboard.copy(&"x".repeat(MAX_TEXT_BYTES + 1));
        assert_eq!(sync.outgoing(&mut clipboard), None);
    }

    #[test]
    fn text_of_any_size_crosses_the_encrypted_stream_in_both_directions() {
        let psk = Psk::generate().unwrap();
        let (host_keys, agent_keys, host, agent) = pair(&psk, &psk);
        let (host_keys, agent_keys) = (host_keys.unwrap(), agent_keys.unwrap());
        let large = "多字节 text ✓\n".repeat(20_000);
        let writer = std::thread::spawn({
            let (keys, stream, large) = (Arc::clone(&host_keys), host.try_clone().unwrap(), large.clone());
            move || {
                let mut sender = Sender::new(keys, stream);
                sender.text("short").unwrap();
                sender.ping().unwrap();
                sender.text(&large).unwrap();
            }
        });
        let mut receiver = Receiver::new(Arc::clone(&agent_keys), agent.try_clone().unwrap());
        assert_eq!(receiver.text().unwrap().as_deref(), Some("short"));
        assert_eq!(receiver.text().unwrap(), None);
        assert_eq!(receiver.text().unwrap().as_deref(), Some(large.as_str()));
        writer.join().unwrap();

        Sender::new(agent_keys, agent).text("back").unwrap();
        assert_eq!(Receiver::new(host_keys, host).text().unwrap().as_deref(), Some("back"));
    }

    #[test]
    fn a_peer_with_the_wrong_key_is_refused() {
        let (host_keys, agent_keys, _host, _agent) = pair(&Psk::generate().unwrap(), &Psk::generate().unwrap());
        assert!(host_keys.is_err());
        assert!(agent_keys.is_err());
    }

    #[test]
    fn tampered_and_oversized_frames_are_rejected() {
        let psk = Psk::generate().unwrap();
        let (host_keys, agent_keys, _host, _agent) = pair(&psk, &psk);
        let (host_keys, agent_keys) = (host_keys.unwrap(), agent_keys.unwrap());
        let mut wire = Vec::new();
        Sender::new(host_keys, &mut wire).text("secret").unwrap();
        assert_eq!(
            Receiver::new(Arc::clone(&agent_keys), wire.as_slice())
                .text()
                .unwrap()
                .as_deref(),
            Some("secret")
        );
        let mut tampered = wire.clone();
        *tampered.last_mut().unwrap() ^= 1;
        assert!(
            Receiver::new(Arc::clone(&agent_keys), tampered.as_slice())
                .text()
                .is_err()
        );
        let oversized = (MAX_FRAME_BYTES as u32 + 1).to_le_bytes();
        assert!(Receiver::new(agent_keys, oversized.as_slice()).text().is_err());
    }
}
