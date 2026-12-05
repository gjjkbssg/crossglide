use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crossglide_core::config::Config;
use crossglide_core::host::{HostCore, Input, Transition};
use crossglide_core::pointer::Point;

use crate::clipboard;
use crate::logger::{info, warning};
use crate::macos;
use crate::net::{self, MAX_DATAGRAM};

const DISPLAY_REFRESH: Duration = Duration::from_secs(2);
const PIN_TOLERANCE: f64 = 1.0;
const PERMISSION_POLL: Duration = Duration::from_secs(2);

struct Visit {
    started: Instant,
    frames_sent: u64,
    retransmits: u64,
}

struct State {
    core: HostCore,
    peer: Option<SocketAddr>,
    pin: Option<Point>,
    visit: Option<Visit>,
    connected: bool,
    blocked: bool,
}

struct Shared {
    state: Mutex<State>,
    socket: UdpSocket,
    start: Instant,
}

impl Shared {
    fn now_us(&self) -> u64 {
        self.start.elapsed().as_micros() as u64
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn apply(state: &mut State, transition: Option<Transition>) {
    let status = state.core.status();
    match transition {
        Some(Transition::Entered { pin }) => {
            state.pin = Some(pin);
            state.visit = Some(Visit {
                started: Instant::now(),
                frames_sent: status.frames_sent,
                retransmits: status.retransmits,
            });
            macos::capture_cursor(pin);
            info!("controlling Windows (Ctrl+Cmd+Esc returns to the Mac)");
        }
        Some(Transition::Left { warp_to }) => {
            macos::release_cursor(warp_to.or(state.pin));
            state.pin = None;
            let round_trip = status
                .rtt_us
                .map_or("unknown".to_owned(), |us| format!("{:.1} ms", us as f64 / 1000.0));
            match state.visit.take() {
                Some(visit) => info!(
                    "back on the Mac after {:.1}s: {} packets sent, {} resent on a timer, round trip {round_trip}",
                    visit.started.elapsed().as_secs_f64(),
                    status.frames_sent.saturating_sub(visit.frames_sent),
                    status.retransmits.saturating_sub(visit.retransmits),
                ),
                None => info!("back on the Mac"),
            }
        }
        None => {}
    }
}

fn report(state: &mut State) {
    let status = state.core.status();
    if status.connected != state.connected {
        state.connected = status.connected;
        match (status.connected, state.peer, status.screen) {
            (true, Some(peer), Some(screen)) => info!(
                "Windows connected from {peer}: {}x{} at {}% scaling",
                screen.w,
                screen.h,
                screen.scale_permille / 10
            ),
            _ => info!("Windows disconnected"),
        }
    }
    if status.inject_blocked != state.blocked {
        state.blocked = status.inject_blocked;
        if status.inject_blocked {
            warning!("Windows is rejecting input (an administrator window or a secure prompt has focus)");
        }
    }
}

fn on_inputs(shared: &Shared, first: Option<Input>, second: Option<Input>) -> bool {
    let now_us = shared.now_us();
    let mut state = shared.lock();
    let mut swallow = state.core.status().remote;
    for input in [first, second].into_iter().flatten() {
        let peer = state.peer;
        let outcome = state.core.on_input(now_us, input, &mut |dest, bytes| {
            net::route(&shared.socket, dest, bytes, None, peer, &[]);
        });
        swallow = outcome.swallow;
        apply(&mut state, outcome.transition);
        if let (Input::Move { x, y, .. }, Some(pin), None) = (input, state.pin, outcome.transition)
            && ((x - pin.x).abs() > PIN_TOLERANCE || (y - pin.y).abs() > PIN_TOLERANCE)
        {
            macos::warp(pin);
        }
    }
    swallow
}

fn network_loop(shared: &Shared) {
    let mut buf = [0u8; MAX_DATAGRAM];
    let mut last_tick_us = 0;
    let mut displays_refreshed = Instant::now();
    loop {
        let interval_us = shared.lock().core.tick_interval_us();
        let _ = shared.socket.set_read_timeout(Some(Duration::from_micros(interval_us)));
        let received = shared.socket.recv_from(&mut buf);
        let now_us = shared.now_us();
        let mut state = shared.lock();
        if let Ok((len, source)) = received {
            let peer = state.peer;
            let outcome = state
                .core
                .on_datagram(now_us, buf.get(..len).unwrap_or_default(), &mut |dest, bytes| {
                    net::route(&shared.socket, dest, bytes, Some(source), peer, &[]);
                });
            if outcome.peer_authenticated {
                state.peer = Some(source);
            }
            apply(&mut state, outcome.transition);
        }
        if now_us.saturating_sub(last_tick_us) >= interval_us {
            last_tick_us = now_us;
            let peer = state.peer;
            let outcome = state.core.on_tick(now_us, &mut |dest, bytes| {
                net::route(&shared.socket, dest, bytes, None, peer, &[]);
            });
            apply(&mut state, outcome.transition);
            report(&mut state);
        }
        if displays_refreshed.elapsed() >= DISPLAY_REFRESH {
            displays_refreshed = Instant::now();
            state.core.set_displays(macos::displays());
        }
    }
}

pub fn run(config: Config, clipboard: clipboard::Factory) -> Result<(), String> {
    let psk = config.key.ok_or("no key is configured; run `crossglide pair` first")?;
    if !macos::accessibility_granted(true) {
        warning!(
            "waiting for Accessibility permission: allow crossglide under System Settings > Privacy & Security > Accessibility"
        );
        while !macos::accessibility_granted(false) {
            std::thread::sleep(PERMISSION_POLL);
        }
        info!("Accessibility permission granted");
    }
    macos::input_monitoring_granted(true);
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, config.port))
        .map_err(|e| format!("cannot listen on UDP port {}: {e}", config.port))?;
    if config.clipboard {
        clipboard::serve(psk.clone(), config.port, clipboard);
    }
    let mut core = HostCore::new(psk, config.host);
    core.set_displays(macos::displays());
    macos::prepare_cursor_control();
    let shared = Arc::new(Shared {
        state: Mutex::new(State {
            core,
            peer: None,
            pin: None,
            visit: None,
            connected: false,
            blocked: false,
        }),
        socket,
        start: Instant::now(),
    });
    info!("waiting for Windows on UDP port {}", config.port);
    let network = Arc::clone(&shared);
    std::thread::Builder::new()
        .name("network".to_owned())
        .spawn(move || network_loop(&network))
        .map_err(|e| format!("cannot start the network thread: {e}"))?;
    macos::run_event_tap(move |first, second| on_inputs(&shared, first, second))
}
