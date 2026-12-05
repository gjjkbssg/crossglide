use std::io::ErrorKind;
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use crossglide_core::agent::{AgentCore, Injector};
use crossglide_core::crypto::Psk;
use crossglide_core::frame::Screen;
use crossglide_core::keys::{Button, Key};

use crate::clipboard;
use crate::logger::{info, warning};
use crate::net::{self, MAX_DATAGRAM};

const ACTIVE_POLL: Duration = Duration::from_millis(5);
const IDLE_POLL: Duration = Duration::from_millis(50);
const TARGET_REFRESH: Duration = Duration::from_secs(3);

pub struct Options {
    pub psk: Psk,
    pub port: u16,
    pub host: Option<String>,
    pub clipboard: Option<clipboard::Factory>,
}

pub struct LogInjector;

impl Injector for LogInjector {
    fn move_to(&mut self, x: i32, y: i32) -> bool {
        info!("move {x},{y}");
        true
    }

    fn wheel(&mut self, vertical: i32, horizontal: i32) -> bool {
        info!("wheel {vertical},{horizontal}");
        true
    }

    fn key(&mut self, key: Key, down: bool) -> bool {
        info!(
            "key {:#04x} scancode {:#06x} {}",
            key.0,
            key.windows_scancode().unwrap_or(0),
            if down { "down" } else { "up" }
        );
        true
    }

    fn button(&mut self, button: Button, down: bool) -> bool {
        info!("button {button:?} {}", if down { "down" } else { "up" });
        true
    }

    fn screen(&mut self) -> Screen {
        Screen {
            x: 0,
            y: 0,
            w: 1920,
            h: 1080,
            scale_permille: 1000,
        }
    }
}

fn discovery_targets(options: &Options, last_host: Option<SocketAddr>) -> Vec<SocketAddr> {
    let mut targets = Vec::new();
    match options.host.as_deref().map(|host| net::resolve(host, options.port)) {
        Some(Ok(addr)) => targets.push(addr),
        Some(Err(_)) | None => targets = net::broadcast_targets(options.port),
    }
    if let Some(addr) = last_host.filter(|addr| !targets.contains(addr)) {
        targets.push(addr);
    }
    targets
}

pub fn run(options: Options, injector: &mut dyn Injector, stop: &AtomicBool) -> Result<(), String> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).map_err(|e| format!("cannot open a UDP socket: {e}"))?;
    socket
        .set_broadcast(true)
        .map_err(|e| format!("cannot enable broadcast: {e}"))?;
    let start = Instant::now();
    let mut core = AgentCore::new(options.psk.clone());
    let mut host: Option<SocketAddr> = None;
    let shared_host = Arc::new(Mutex::new(None));
    if let Some(factory) = options.clipboard {
        clipboard::dial(options.psk.clone(), Arc::clone(&shared_host), factory);
    }
    let mut targets = discovery_targets(&options, host);
    let mut refreshed = Instant::now();
    let mut connected = false;
    let mut buf = [0u8; MAX_DATAGRAM];
    match options
        .host
        .as_deref()
        .map(|name| (name, net::resolve(name, options.port)))
    {
        Some((name, Ok(_))) => info!("looking for the Mac at {name}"),
        Some((_, Err(e))) => warning!("{e}; searching the local network instead"),
        None => info!("looking for the Mac on the local network (UDP port {})", options.port),
    }
    while !stop.load(Ordering::SeqCst) {
        if !connected && refreshed.elapsed() >= TARGET_REFRESH {
            targets = discovery_targets(&options, host);
            refreshed = Instant::now();
        }
        let _ = socket.set_read_timeout(Some(if core.is_active() { ACTIVE_POLL } else { IDLE_POLL }));
        let mut received = socket.recv_from(&mut buf);
        if let Err(e) = &received
            && !matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut)
        {
            std::thread::sleep(Duration::from_millis(1));
        }
        let now_us = start.elapsed().as_micros() as u64;
        if received.is_ok() {
            let _ = socket.set_nonblocking(true);
        }
        while let Ok((len, source)) = received {
            let data = buf.get(..len).unwrap_or_default();
            let outcome = core.on_datagram(now_us, data, injector, &mut |dest, bytes| {
                net::route(&socket, dest, bytes, Some(source), host, &targets);
            });
            if outcome.host_authenticated {
                host = Some(source);
            }
            received = socket.recv_from(&mut buf);
        }
        let _ = socket.set_nonblocking(false);
        core.flush(now_us, injector, &mut |dest, bytes| {
            net::route(&socket, dest, bytes, None, host, &targets)
        });
        core.on_tick(now_us, injector, &mut |dest, bytes| {
            net::route(&socket, dest, bytes, None, host, &targets)
        });
        if core.is_connected() != connected {
            connected = core.is_connected();
            *shared_host.lock().unwrap_or_else(PoisonError::into_inner) = host.filter(|_| connected);
            match (connected, host) {
                (true, Some(addr)) => info!("connected to the Mac at {addr}"),
                _ => info!("connection to the Mac lost; searching again"),
            }
        }
    }
    core.release_all(injector);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossglide_core::host::{HostConfig, HostCore, Input, Transition};
    use crossglide_core::pointer::Rect;

    struct Recorder(Arc<Mutex<Vec<String>>>);

    impl Recorder {
        fn log(&self, entry: String) -> bool {
            self.0.lock().unwrap().push(entry);
            true
        }
    }

    impl Injector for Recorder {
        fn move_to(&mut self, x: i32, y: i32) -> bool {
            self.log(format!("move {x},{y}"))
        }

        fn wheel(&mut self, vertical: i32, horizontal: i32) -> bool {
            self.log(format!("wheel {vertical},{horizontal}"))
        }

        fn key(&mut self, key: Key, down: bool) -> bool {
            self.log(format!("key {:#x} {down}", key.0))
        }

        fn button(&mut self, button: Button, down: bool) -> bool {
            self.log(format!("button {button:?} {down}"))
        }

        fn screen(&mut self) -> Screen {
            Screen {
                x: 0,
                y: 0,
                w: 1920,
                h: 1080,
                scale_permille: 1500,
            }
        }
    }

    #[test]
    fn the_agent_loop_connects_and_injects_over_real_udp() {
        static STOP: AtomicBool = AtomicBool::new(false);
        let psk = Psk::generate().unwrap();
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        socket.set_read_timeout(Some(Duration::from_millis(2))).unwrap();
        let port = socket.local_addr().unwrap().port();
        let log = Arc::new(Mutex::new(Vec::new()));
        let agent = std::thread::spawn({
            let (psk, log) = (psk.clone(), Arc::clone(&log));
            move || {
                run(
                    Options {
                        psk,
                        port,
                        host: Some(format!("127.0.0.1:{port}")),
                        clipboard: None,
                    },
                    &mut Recorder(log),
                    &STOP,
                )
            }
        });

        let mut host = HostCore::new(psk, HostConfig::default());
        host.set_displays(vec![Rect {
            x: 0.0,
            y: 0.0,
            w: 1440.0,
            h: 900.0,
        }]);
        let start = Instant::now();
        let mut peer = None;
        let mut buf = [0u8; MAX_DATAGRAM];
        let mut typed = false;
        let expected = [
            "move 0,540",
            "move 150,540",
            "key 0xe0 true",
            "key 0x6 true",
            "key 0x6 false",
            "key 0xe0 false",
        ];
        while log.lock().unwrap().as_slice() != expected {
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "timed out; agent saw {:?}",
                log.lock().unwrap()
            );
            let now_us = start.elapsed().as_micros() as u64;
            if let Ok((len, source)) = socket.recv_from(&mut buf) {
                let outcome = host.on_datagram(now_us, &buf[..len], &mut |dest, bytes| {
                    net::route(&socket, dest, bytes, Some(source), peer, &[]);
                });
                if outcome.peer_authenticated {
                    peer = Some(source);
                }
            }
            let mut send = |dest, bytes: &[u8]| net::route(&socket, dest, bytes, None, peer, &[]);
            host.on_tick(now_us, &mut send);
            if !typed && host.status().screen.is_some_and(|screen| screen.w == 1920) {
                typed = true;
                let entered = host.on_input(
                    now_us,
                    Input::Move {
                        x: 1439.0,
                        y: 450.0,
                        dx: 4.0,
                        dy: 0.0,
                    },
                    &mut send,
                );
                assert!(matches!(entered.transition, Some(Transition::Entered { .. })));
                host.on_input(
                    now_us,
                    Input::Move {
                        x: 1439.0,
                        y: 450.0,
                        dx: 100.0,
                        dy: 0.0,
                    },
                    &mut send,
                );
                for (key, down) in [
                    (Key::LEFT_GUI, true),
                    (Key::C, true),
                    (Key::C, false),
                    (Key::LEFT_GUI, false),
                ] {
                    host.on_input(now_us, Input::Key { key, down }, &mut send);
                }
            }
        }
        STOP.store(true, Ordering::SeqCst);
        assert_eq!(agent.join().unwrap(), Ok(()));
    }
}
