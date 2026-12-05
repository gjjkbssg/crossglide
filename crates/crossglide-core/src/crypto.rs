use std::fmt;

use snow::{Builder, HandshakeState, StatelessTransportState};

use crate::wire::{Put, Reader, WireError};

pub const PROTOCOL_VERSION: u8 = 1;

const NOISE_PATTERN: &str = "Noise_NNpsk0_25519_ChaChaPoly_BLAKE2s";
const TAG_LEN: usize = 16;
const HANDSHAKE_OVERHEAD: usize = 32 + TAG_LEN;
const REPLAY_WINDOW: u64 = 64;

const TYPE_HELLO: u8 = 1;
const TYPE_WELCOME: u8 = 2;
const TYPE_DATA: u8 = 3;

#[derive(Debug)]
pub enum CryptoError {
    Rng,
    Noise(snow::Error),
    Replay,
    Wire(WireError),
}

impl fmt::Display for CryptoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Rng => write!(f, "system random number generator failed"),
            Self::Noise(e) => write!(f, "noise: {e}"),
            Self::Replay => write!(f, "replayed or stale packet"),
            Self::Wire(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for CryptoError {}

impl From<snow::Error> for CryptoError {
    fn from(e: snow::Error) -> Self {
        Self::Noise(e)
    }
}

impl From<WireError> for CryptoError {
    fn from(e: WireError) -> Self {
        Self::Wire(e)
    }
}

pub fn random_u32() -> Result<u32, CryptoError> {
    let mut b = [0u8; 4];
    getrandom::fill(&mut b).map_err(|_| CryptoError::Rng)?;
    Ok(u32::from_le_bytes(b))
}

#[derive(Clone, PartialEq, Eq)]
pub struct Psk([u8; 32]);

impl Psk {
    pub fn generate() -> Result<Self, CryptoError> {
        let mut key = [0u8; 32];
        getrandom::fill(&mut key).map_err(|_| CryptoError::Rng)?;
        Ok(Self(key))
    }

    pub fn from_hex(s: &str) -> Option<Self> {
        let s = s.trim();
        if s.len() != 64 || !s.is_ascii() {
            return None;
        }
        let mut key = [0u8; 32];
        for (i, byte) in key.iter_mut().enumerate() {
            *byte = u8::from_str_radix(s.get(i * 2..i * 2 + 2)?, 16).ok()?;
        }
        Some(Self(key))
    }

    pub fn to_hex(&self) -> String {
        self.0.iter().map(|b| format!("{b:02x}")).collect()
    }
}

impl fmt::Debug for Psk {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Psk(<redacted>)")
    }
}

fn builder(psk: &Psk) -> Result<Builder<'_>, CryptoError> {
    Ok(Builder::new(NOISE_PATTERN.parse()?).psk(0, &psk.0)?)
}

pub struct Initiator(HandshakeState);

impl Initiator {
    pub fn start(psk: &Psk, payload: &[u8]) -> Result<(Self, Vec<u8>), CryptoError> {
        let mut hs = builder(psk)?.build_initiator()?;
        let mut message = vec![0u8; payload.len() + HANDSHAKE_OVERHEAD];
        let n = hs.write_message(payload, &mut message)?;
        message.truncate(n);
        Ok((Self(hs), message))
    }

    pub fn finish(mut self, message: &[u8]) -> Result<(Transport, Vec<u8>), CryptoError> {
        let mut payload = vec![0u8; message.len()];
        let n = self.0.read_message(message, &mut payload)?;
        payload.truncate(n);
        Ok((Transport::new(self.0.into_stateless_transport_mode()?), payload))
    }
}

pub struct Response {
    pub transport: Transport,
    pub payload: Vec<u8>,
    pub reply: Vec<u8>,
}

pub fn respond(psk: &Psk, message: &[u8], reply_payload: &[u8]) -> Result<Response, CryptoError> {
    let mut hs = builder(psk)?.build_responder()?;
    let mut payload = vec![0u8; message.len()];
    let n = hs.read_message(message, &mut payload)?;
    payload.truncate(n);
    let mut reply = vec![0u8; reply_payload.len() + HANDSHAKE_OVERHEAD];
    let n = hs.write_message(reply_payload, &mut reply)?;
    reply.truncate(n);
    Ok(Response {
        transport: Transport::new(hs.into_stateless_transport_mode()?),
        payload,
        reply,
    })
}

#[derive(Default)]
struct ReplayWindow {
    next: u64,
    seen: u64,
}

impl ReplayWindow {
    fn accepts(&self, counter: u64) -> bool {
        if counter >= self.next {
            return true;
        }
        let age = self.next - 1 - counter;
        age < REPLAY_WINDOW && self.seen & (1 << age) == 0
    }

    fn mark(&mut self, counter: u64) {
        if counter >= self.next {
            let shift = counter + 1 - self.next;
            self.seen = if shift >= REPLAY_WINDOW { 0 } else { self.seen << shift };
            self.seen |= 1;
            self.next = counter + 1;
        } else {
            let age = self.next - 1 - counter;
            if age < REPLAY_WINDOW {
                self.seen |= 1 << age;
            }
        }
    }
}

pub struct Transport {
    state: StatelessTransportState,
    send_counter: u64,
    replay: ReplayWindow,
}

impl Transport {
    fn new(state: StatelessTransportState) -> Self {
        Self {
            state,
            send_counter: 0,
            replay: ReplayWindow::default(),
        }
    }

    pub fn seal(&mut self, session_id: u32, plaintext: &[u8], out: &mut Vec<u8>) -> Result<(), CryptoError> {
        let counter = self.send_counter;
        self.send_counter += 1;
        out.clear();
        out.put_u8(TYPE_DATA);
        out.put_u32(session_id);
        out.put_u64(counter);
        let header = out.len();
        out.resize(header + plaintext.len() + TAG_LEN, 0);
        let body = out.get_mut(header..).ok_or(WireError::Truncated)?;
        let n = self.state.write_message(counter, plaintext, body)?;
        out.truncate(header + n);
        Ok(())
    }

    pub fn open(&mut self, counter: u64, ciphertext: &[u8]) -> Result<Vec<u8>, CryptoError> {
        if !self.replay.accepts(counter) {
            return Err(CryptoError::Replay);
        }
        let mut plaintext = vec![0u8; ciphertext.len()];
        let n = self.state.read_message(counter, ciphertext, &mut plaintext)?;
        plaintext.truncate(n);
        self.replay.mark(counter);
        Ok(plaintext)
    }
}

pub struct StreamKeys(StatelessTransportState);

impl StreamKeys {
    pub fn encrypt(&self, counter: u64, plaintext: &[u8]) -> Result<Vec<u8>, CryptoError> {
        let mut out = vec![0u8; plaintext.len() + TAG_LEN];
        let n = self.0.write_message(counter, plaintext, &mut out)?;
        out.truncate(n);
        Ok(out)
    }

    pub fn decrypt(&self, counter: u64, ciphertext: &[u8]) -> Result<Vec<u8>, CryptoError> {
        let mut out = vec![0u8; ciphertext.len()];
        let n = self.0.read_message(counter, ciphertext, &mut out)?;
        out.truncate(n);
        Ok(out)
    }
}

impl Transport {
    pub fn into_stream_keys(self) -> StreamKeys {
        StreamKeys(self.state)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Datagram<'a> {
    Hello {
        hello_id: u32,
        noise: &'a [u8],
    },
    Welcome {
        hello_id: u32,
        noise: &'a [u8],
    },
    Data {
        session_id: u32,
        counter: u64,
        ciphertext: &'a [u8],
    },
}

impl<'a> Datagram<'a> {
    pub fn parse(buf: &'a [u8]) -> Result<Self, WireError> {
        let mut r = Reader::new(buf);
        match r.u8()? {
            kind @ (TYPE_HELLO | TYPE_WELCOME) => {
                let version = r.u8()?;
                if version != PROTOCOL_VERSION {
                    return Err(WireError::Version(version));
                }
                let hello_id = r.u32()?;
                let noise = r.rest();
                Ok(if kind == TYPE_HELLO {
                    Self::Hello { hello_id, noise }
                } else {
                    Self::Welcome { hello_id, noise }
                })
            }
            TYPE_DATA => Ok(Self::Data {
                session_id: r.u32()?,
                counter: r.u64()?,
                ciphertext: r.rest(),
            }),
            _ => Err(WireError::Invalid),
        }
    }

    pub fn encode_handshake(&self) -> Vec<u8> {
        let mut out = Vec::new();
        match self {
            Self::Hello { hello_id, noise } | Self::Welcome { hello_id, noise } => {
                out.put_u8(if matches!(self, Self::Hello { .. }) {
                    TYPE_HELLO
                } else {
                    TYPE_WELCOME
                });
                out.put_u8(PROTOCOL_VERSION);
                out.put_u32(*hello_id);
                out.extend_from_slice(noise);
            }
            Self::Data { .. } => {}
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair() -> (Transport, Transport) {
        let psk = Psk::generate().unwrap();
        let (initiator, hello) = Initiator::start(&psk, b"hi").unwrap();
        let response = respond(&psk, &hello, b"welcome").unwrap();
        assert_eq!(response.payload, b"hi");
        let (agent, payload) = initiator.finish(&response.reply).unwrap();
        assert_eq!(payload, b"welcome");
        (agent, response.transport)
    }

    fn data(packet: &[u8]) -> (u64, &[u8]) {
        match Datagram::parse(packet).unwrap() {
            Datagram::Data {
                counter, ciphertext, ..
            } => (counter, ciphertext),
            other => panic!("expected data, got {other:?}"),
        }
    }

    #[test]
    fn psk_hex_round_trips_and_rejects_garbage() {
        let psk = Psk::generate().unwrap();
        assert_eq!(Psk::from_hex(&psk.to_hex()), Some(psk.clone()));
        assert_eq!(Psk::from_hex("abc"), None);
        assert_eq!(Psk::from_hex(&"zz".repeat(32)), None);
        assert!(!format!("{psk:?}").contains(&psk.to_hex()));
    }

    #[test]
    fn both_directions_decrypt_after_handshake() {
        let (mut agent, mut host) = pair();
        let mut packet = Vec::new();
        host.seal(7, b"to agent", &mut packet).unwrap();
        let (counter, ciphertext) = data(&packet);
        assert_eq!(agent.open(counter, ciphertext).unwrap(), b"to agent");
        agent.seal(7, b"to host", &mut packet).unwrap();
        let (counter, ciphertext) = data(&packet);
        assert_eq!(host.open(counter, ciphertext).unwrap(), b"to host");
    }

    #[test]
    fn wrong_psk_cannot_complete_handshake() {
        let (_, hello) = Initiator::start(&Psk::generate().unwrap(), b"").unwrap();
        assert!(respond(&Psk::generate().unwrap(), &hello, b"").is_err());
    }

    #[test]
    fn tampered_reply_consumes_the_attempt_and_a_fresh_one_succeeds() {
        let psk = Psk::generate().unwrap();
        let (initiator, hello) = Initiator::start(&psk, b"").unwrap();
        let mut reply = respond(&psk, &hello, b"").unwrap().reply;
        *reply.last_mut().unwrap() ^= 1;
        assert!(initiator.finish(&reply).is_err());
        let (initiator, hello) = Initiator::start(&psk, b"").unwrap();
        let reply = respond(&psk, &hello, b"").unwrap().reply;
        assert!(initiator.finish(&reply).is_ok());
    }

    #[test]
    fn duplicates_and_tampering_are_rejected_but_reordering_is_accepted() {
        let (mut agent, mut host) = pair();
        let packets: Vec<Vec<u8>> = (0..4u8)
            .map(|i| {
                let mut p = Vec::new();
                host.seal(1, &[i], &mut p).unwrap();
                p
            })
            .collect();
        for i in [2usize, 0, 3, 1] {
            let (counter, ciphertext) = data(&packets[i]);
            assert_eq!(agent.open(counter, ciphertext).unwrap(), [i as u8]);
        }
        for packet in &packets {
            let (counter, ciphertext) = data(packet);
            assert!(matches!(agent.open(counter, ciphertext), Err(CryptoError::Replay)));
        }
        let mut forged = Vec::new();
        host.seal(1, b"x", &mut forged).unwrap();
        *forged.last_mut().unwrap() ^= 1;
        let (counter, ciphertext) = data(&forged);
        assert!(matches!(agent.open(counter, ciphertext), Err(CryptoError::Noise(_))));
    }

    #[test]
    fn replay_window_drops_packets_older_than_the_window() {
        let mut w = ReplayWindow::default();
        w.mark(0);
        w.mark(200);
        assert!(!w.accepts(0));
        assert!(!w.accepts(200 - REPLAY_WINDOW));
        assert!(w.accepts(200 - REPLAY_WINDOW + 1));
        assert!(w.accepts(201));
    }

    #[test]
    fn handshake_datagrams_round_trip_and_reject_other_versions() {
        let hello = Datagram::Hello {
            hello_id: 42,
            noise: b"noise",
        };
        let mut bytes = hello.encode_handshake();
        assert_eq!(Datagram::parse(&bytes).unwrap(), hello);
        bytes[1] = PROTOCOL_VERSION + 1;
        assert_eq!(Datagram::parse(&bytes), Err(WireError::Version(PROTOCOL_VERSION + 1)));
        assert_eq!(Datagram::parse(&[9, 9, 9]), Err(WireError::Invalid));
    }
}
