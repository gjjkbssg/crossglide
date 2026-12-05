use std::io;
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use crossglide_core::clipboard::{self as wire, Clipboard, Receiver, Sender, Sync};
use crossglide_core::crypto::{Psk, StreamKeys};

use crate::logger::{info, warning};

const POLL: Duration = Duration::from_millis(400);
const PING: Duration = Duration::from_secs(5);
const IDLE_LIMIT: Duration = Duration::from_secs(20);
const HANDSHAKE_LIMIT: Duration = Duration::from_secs(5);
const RETRY: Duration = Duration::from_secs(2);

pub type Factory = fn() -> Option<Box<dyn Clipboard>>;

fn session(
    stream: &TcpStream,
    keys: Arc<StreamKeys>,
    clipboard: &mut dyn Clipboard,
    newest: &AtomicU64,
) -> io::Result<()> {
    let id = newest.fetch_add(1, Ordering::SeqCst) + 1;
    stream.set_read_timeout(Some(IDLE_LIMIT))?;
    stream.set_nodelay(true)?;
    let mut sender = Sender::new(Arc::clone(&keys), stream.try_clone()?);
    let mut receiver = Receiver::new(keys, stream.try_clone()?);
    let (incoming, received) = mpsc::channel();
    std::thread::Builder::new()
        .name("clipboard-reader".to_owned())
        .spawn(move || {
            while let Ok(message) = receiver.text() {
                if incoming.send(message).is_err() {
                    break;
                }
            }
        })?;
    let mut sync = Sync::default();
    let mut last_sent = Instant::now();
    loop {
        match received.recv_timeout(POLL) {
            Ok(Some(text)) => {
                info!("clipboard: received {} characters", text.chars().count());
                sync.incoming(clipboard, text);
            }
            Ok(None) | Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        }
        if newest.load(Ordering::SeqCst) != id {
            return Ok(());
        }
        if let Some(text) = sync.outgoing(clipboard) {
            sender.text(&text)?;
            info!("clipboard: sent {} characters", text.chars().count());
            last_sent = Instant::now();
        } else if last_sent.elapsed() >= PING {
            sender.ping()?;
            last_sent = Instant::now();
        }
    }
}

fn run_session(mut stream: TcpStream, psk: &Psk, initiate: bool, factory: Factory, newest: &AtomicU64) {
    let _ = stream.set_read_timeout(Some(HANDSHAKE_LIMIT));
    let _ = stream.set_write_timeout(Some(HANDSHAKE_LIMIT));
    let keys = if initiate {
        wire::connect(psk, &mut stream)
    } else {
        wire::accept(psk, &mut stream)
    };
    let (Ok(keys), Some(mut clipboard)) = (keys, factory()) else {
        return;
    };
    info!("clipboard sharing is on");
    if let Err(e) = session(&stream, keys, clipboard.as_mut(), newest) {
        warning!("clipboard sharing stopped: {e}");
    }
    let _ = stream.shutdown(Shutdown::Both);
}

fn spawn(name: &str, body: impl FnOnce() + Send + 'static) {
    if let Err(e) = std::thread::Builder::new().name(name.to_owned()).spawn(body) {
        warning!("cannot start the {name} thread: {e}");
    }
}

#[cfg(any(target_os = "macos", test))]
pub fn serve(psk: Psk, port: u16, factory: Factory) {
    use std::net::{Ipv4Addr, TcpListener};
    spawn("clipboard", move || {
        let listener = match TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)) {
            Ok(listener) => listener,
            Err(e) => return warning!("clipboard sharing is off: cannot listen on TCP port {port}: {e}"),
        };
        let newest = Arc::new(AtomicU64::new(0));
        for stream in listener.incoming().flatten() {
            let (psk, newest) = (psk.clone(), Arc::clone(&newest));
            spawn("clipboard-session", move || {
                run_session(stream, &psk, false, factory, &newest)
            });
        }
    });
}

pub fn dial(psk: Psk, host: Arc<Mutex<Option<SocketAddr>>>, factory: Factory) {
    spawn("clipboard", move || {
        let newest = AtomicU64::new(0);
        loop {
            let target = *host.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(Ok(stream)) = target.map(|addr| TcpStream::connect_timeout(&addr, HANDSHAKE_LIMIT)) {
                run_session(stream, &psk, true, factory, &newest);
            }
            std::thread::sleep(RETRY);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, TcpListener};
    use std::sync::mpsc::{Receiver as Inbox, Sender as Outbox};

    struct Scripted {
        copies: Inbox<String>,
        pasted: Outbox<String>,
    }

    impl Clipboard for Scripted {
        fn take_change(&mut self) -> Option<String> {
            self.copies.try_recv().ok()
        }

        fn set(&mut self, text: &str) {
            let _ = self.pasted.send(text.to_owned());
        }
    }

    type Ends = (Outbox<String>, Inbox<String>);

    static MAC: Mutex<Option<Scripted>> = Mutex::new(None);
    static WINDOWS: Mutex<Option<Scripted>> = Mutex::new(None);

    fn scripted(slot: &Mutex<Option<Scripted>>) -> Ends {
        let (copy, copies) = mpsc::channel();
        let (pasted, pastes) = mpsc::channel();
        *slot.lock().unwrap() = Some(Scripted { copies, pasted });
        (copy, pastes)
    }

    fn take(slot: &Mutex<Option<Scripted>>) -> Option<Box<dyn Clipboard>> {
        slot.lock()
            .unwrap()
            .take()
            .map(|clipboard| Box::new(clipboard) as Box<dyn Clipboard>)
    }

    #[test]
    fn copies_cross_a_real_tcp_connection_in_both_directions() {
        let (mac_copy, mac_pastes) = scripted(&MAC);
        let (windows_copy, windows_pastes) = scripted(&WINDOWS);
        let psk = Psk::generate().unwrap();
        let port = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        serve(psk.clone(), port, || take(&MAC));
        let host = Arc::new(Mutex::new(Some(SocketAddr::from((Ipv4Addr::LOCALHOST, port)))));
        dial(psk, host, || take(&WINDOWS));

        let wait = Duration::from_secs(15);
        mac_copy.send("from the mac ✓".to_owned()).unwrap();
        assert_eq!(windows_pastes.recv_timeout(wait).unwrap(), "from the mac ✓");
        windows_copy.send("from windows".to_owned()).unwrap();
        assert_eq!(mac_pastes.recv_timeout(wait).unwrap(), "from windows");
        assert!(
            windows_pastes.recv_timeout(Duration::from_secs(1)).is_err(),
            "the text was echoed back"
        );
    }
}
