use std::collections::VecDeque;

use crate::crypto::{self, Datagram, Psk, Transport};
use crate::frame::{Action, AgentFrame, Event, Frame, HostFrame, MAX_EVENTS_PER_FRAME, Pointer, Screen};
use crate::keymap::{KeyMapper, KeyOut, KeymapConfig};
use crate::keys::{Button, Key};
use crate::link::{
    Dest, HEARTBEAT_ACTIVE_US, HEARTBEAT_IDLE_US, LINK_TIMEOUT_US, RTO_INITIAL_US, RTO_MAX_US, RTO_MIN_US, Send,
    stamp_ms,
};
use crate::pointer::{Point, PointerModel, Rect, RemoteMove, Side};

const PENDING_TTL_US: u64 = 5_000_000;
const MAX_PENDING: usize = 8;
const MAX_QUEUE: usize = 1024;
const MAX_RTT_SAMPLE_MS: u32 = 10_000;
const WHEEL_NOTCH: f64 = 120.0;
const WHEEL_UNITS_PER_POINT: f64 = 1.2;
const WHEEL_UNITS_PER_LINE: f64 = 40.0;

#[derive(Debug, Clone, PartialEq)]
pub struct HostConfig {
    pub side: Side,
    pub speed: f64,
    pub scroll_speed: f64,
    pub invert_scroll: bool,
    pub smooth_scroll: bool,
    pub keymap: KeymapConfig,
}

impl Default for HostConfig {
    fn default() -> Self {
        Self {
            side: Side::Right,
            speed: 1.0,
            scroll_speed: 1.0,
            invert_scroll: false,
            smooth_scroll: true,
            keymap: KeymapConfig::mac(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Input {
    Move { x: f64, y: f64, dx: f64, dy: f64 },
    Button { button: Button, down: bool },
    Scroll { continuous: bool, dv: f64, dh: f64 },
    Key { key: Key, down: bool },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Transition {
    Entered { pin: Point },
    Left { warp_to: Option<Point> },
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Outcome {
    pub swallow: bool,
    pub transition: Option<Transition>,
    pub peer_authenticated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HostStatus {
    pub connected: bool,
    pub remote: bool,
    pub rtt_us: Option<u64>,
    pub screen: Option<Screen>,
    pub inject_blocked: bool,
    pub frames_sent: u64,
    pub retransmits: u64,
    pub rejected_handshakes: u64,
}

struct Pending {
    session_id: u32,
    transport: Transport,
    created_us: u64,
}

struct Link {
    session_id: u32,
    transport: Transport,
    screen: Screen,
    inject_blocked: bool,
    queue: VecDeque<Event>,
    first_seq: u32,
    last_send_us: u64,
    last_recv_us: u64,
    srtt_us: Option<u64>,
}

impl Link {
    fn rto_us(&self) -> u64 {
        self.srtt_us
            .map_or(RTO_INITIAL_US, |srtt| (2 * srtt + 2_000).clamp(RTO_MIN_US, RTO_MAX_US))
    }

    fn on_agent_frame(&mut self, now_us: u64, frame: &AgentFrame) {
        self.last_recv_us = now_us;
        self.screen = frame.screen;
        self.inject_blocked = frame.inject_blocked;
        while self.first_seq <= frame.ack && self.queue.pop_front().is_some() {
            self.first_seq = self.first_seq.wrapping_add(1);
        }
        if let Some(echo) = frame.echo {
            let sample_ms = stamp_ms(now_us)
                .wrapping_sub(echo.stamp_ms)
                .saturating_sub(u32::from(echo.hold_ms));
            if sample_ms <= MAX_RTT_SAMPLE_MS {
                let sample_us = u64::from(sample_ms) * 1000;
                self.srtt_us = Some(self.srtt_us.map_or(sample_us, |srtt| (srtt * 7 + sample_us) / 8));
            }
        }
    }
}

pub struct HostCore {
    psk: Psk,
    config: HostConfig,
    pointer: PointerModel,
    keymap: KeyMapper,
    held_modifiers: Vec<Key>,
    buttons: u8,
    remote_buttons: u8,
    wheel_v: f64,
    wheel_h: f64,
    last_position: (i32, i32),
    link: Option<Link>,
    pending: Vec<Pending>,
    frames_sent: u64,
    retransmits: u64,
    rejected_handshakes: u64,
    frame_buf: Vec<u8>,
    packet_buf: Vec<u8>,
    keys_buf: Vec<KeyOut>,
}

impl HostCore {
    pub fn new(psk: Psk, config: HostConfig) -> Self {
        Self {
            psk,
            pointer: PointerModel::new(config.side, config.speed),
            keymap: KeyMapper::new(config.keymap.clone()),
            config,
            held_modifiers: Vec::new(),
            buttons: 0,
            remote_buttons: 0,
            wheel_v: 0.0,
            wheel_h: 0.0,
            last_position: (0, 0),
            link: None,
            pending: Vec::new(),
            frames_sent: 0,
            retransmits: 0,
            rejected_handshakes: 0,
            frame_buf: Vec::new(),
            packet_buf: Vec::new(),
            keys_buf: Vec::new(),
        }
    }

    pub fn set_displays(&mut self, displays: Vec<Rect>) {
        self.pointer.set_displays(displays);
    }

    pub fn status(&self) -> HostStatus {
        HostStatus {
            connected: self.link.is_some(),
            remote: self.pointer.is_remote(),
            rtt_us: self.link.as_ref().and_then(|l| l.srtt_us),
            screen: self.link.as_ref().map(|l| l.screen),
            inject_blocked: self.link.as_ref().is_some_and(|l| l.inject_blocked),
            frames_sent: self.frames_sent,
            retransmits: self.retransmits,
            rejected_handshakes: self.rejected_handshakes,
        }
    }

    pub fn tick_interval_us(&self) -> u64 {
        match &self.link {
            None => 100_000,
            Some(link) if !link.queue.is_empty() => 2_000,
            Some(_) if self.pointer.is_remote() => 10_000,
            Some(_) => 50_000,
        }
    }

    pub fn on_input(&mut self, now_us: u64, input: Input, send: Send) -> Outcome {
        match input {
            Input::Key { key, down } => {
                if key.is_modifier() {
                    self.held_modifiers.retain(|k| *k != key);
                    if down {
                        self.held_modifiers.push(key);
                    }
                }
                if !self.pointer.is_remote() {
                    return Outcome::default();
                }
                if down && key == Key::ESCAPE && self.escape_chord_held() {
                    return self.leave(now_us, send);
                }
                self.keys_buf.clear();
                self.keymap.on_key(key, down, &mut self.keys_buf);
                self.push_keys();
                self.send_frame(now_us, false, Dest::Peer, send);
                Outcome {
                    swallow: true,
                    ..Outcome::default()
                }
            }
            Input::Button { button, down } => {
                self.buttons = if down {
                    self.buttons | button.mask()
                } else {
                    self.buttons & !button.mask()
                };
                if !self.pointer.is_remote() {
                    return Outcome::default();
                }
                if down || self.remote_buttons & button.mask() != 0 {
                    self.remote_buttons = if down {
                        self.remote_buttons | button.mask()
                    } else {
                        self.remote_buttons & !button.mask()
                    };
                    self.push(Action::Button { button, down });
                    self.send_frame(now_us, false, Dest::Peer, send);
                }
                Outcome {
                    swallow: true,
                    ..Outcome::default()
                }
            }
            Input::Move { x, y, dx, dy } => {
                if self.pointer.is_remote() {
                    return match self.pointer.move_remote(dx, dy, self.remote_buttons == 0) {
                        RemoteMove::Moved => {
                            self.send_frame(now_us, false, Dest::Peer, send);
                            Outcome {
                                swallow: true,
                                ..Outcome::default()
                            }
                        }
                        RemoteMove::Leave { warp_to } => self.finish_leave(Some(warp_to), now_us, send),
                    };
                }
                let Some(screen) = self.link.as_ref().map(|l| l.screen) else {
                    return Outcome::default();
                };
                if self.buttons != 0 {
                    return Outcome::default();
                }
                match self.pointer.try_enter(Point { x, y }, dx, dy, screen) {
                    Some(pin) => self.enter(pin, now_us, send),
                    None => Outcome::default(),
                }
            }
            Input::Scroll { continuous, dv, dh } => {
                if !self.pointer.is_remote() {
                    return Outcome::default();
                }
                let unit = if continuous {
                    WHEEL_UNITS_PER_POINT
                } else {
                    WHEEL_UNITS_PER_LINE
                };
                let scale = unit * self.config.scroll_speed * if self.config.invert_scroll { -1.0 } else { 1.0 };
                self.wheel_v += dv * scale;
                self.wheel_h -= dh * scale;
                self.send_frame(now_us, false, Dest::Peer, send);
                Outcome {
                    swallow: true,
                    ..Outcome::default()
                }
            }
        }
    }

    pub fn on_datagram(&mut self, now_us: u64, data: &[u8], send: Send) -> Outcome {
        match Datagram::parse(data) {
            Ok(Datagram::Hello { hello_id, noise }) => {
                self.on_hello(now_us, hello_id, noise, send);
                Outcome::default()
            }
            Ok(Datagram::Data {
                session_id,
                counter,
                ciphertext,
            }) => self.on_data(now_us, session_id, counter, ciphertext, send),
            _ => Outcome::default(),
        }
    }

    pub fn on_tick(&mut self, now_us: u64, send: Send) -> Outcome {
        self.pending
            .retain(|p| now_us.saturating_sub(p.created_us) < PENDING_TTL_US);
        let Some(link) = self.link.as_ref() else {
            return Outcome::default();
        };
        let idle_us = now_us.saturating_sub(link.last_send_us);
        let overflowing = link.queue.len() > MAX_QUEUE;
        if overflowing || now_us.saturating_sub(link.last_recv_us) > LINK_TIMEOUT_US {
            self.link = None;
            return self.abandon_remote();
        }
        let heartbeat_us = if self.pointer.is_remote() {
            HEARTBEAT_ACTIVE_US
        } else {
            HEARTBEAT_IDLE_US
        };
        if !link.queue.is_empty() && idle_us >= link.rto_us() {
            self.retransmits += 1;
            self.send_frame(now_us, true, Dest::Peer, send);
        } else if idle_us >= heartbeat_us {
            self.send_frame(now_us, true, Dest::Peer, send);
        }
        Outcome::default()
    }

    fn escape_chord_held(&self) -> bool {
        let held = |a: Key, b: Key| self.held_modifiers.iter().any(|k| *k == a || *k == b);
        held(Key::LEFT_CTRL, Key::RIGHT_CTRL) && held(Key::LEFT_GUI, Key::RIGHT_GUI)
    }

    fn snapshot(&mut self) -> Pointer {
        if let Some(position) = self.pointer.position() {
            self.last_position = position;
        }
        let units = |total: f64| {
            let total = if self.config.smooth_scroll {
                total.round()
            } else {
                (total / WHEEL_NOTCH).trunc() * WHEEL_NOTCH
            };
            total as i32
        };
        Pointer {
            x: self.last_position.0,
            y: self.last_position.1,
            wheel_v: units(self.wheel_v),
            wheel_h: units(self.wheel_h),
        }
    }

    fn push(&mut self, action: Action) {
        let at = self.snapshot();
        if let Some(link) = self.link.as_mut() {
            link.queue.push_back(Event { at, action });
        }
    }

    fn push_keys(&mut self) {
        let keys = std::mem::take(&mut self.keys_buf);
        for out in &keys {
            self.push(Action::Key {
                key: out.key,
                down: out.down,
            });
        }
        self.keys_buf = keys;
    }

    fn enter(&mut self, pin: Point, now_us: u64, send: Send) -> Outcome {
        self.push(Action::Enter);
        self.keys_buf.clear();
        self.keymap.enter(&self.held_modifiers, &mut self.keys_buf);
        self.push_keys();
        self.send_frame(now_us, true, Dest::Peer, send);
        Outcome {
            swallow: true,
            transition: Some(Transition::Entered { pin }),
            ..Outcome::default()
        }
    }

    fn leave(&mut self, now_us: u64, send: Send) -> Outcome {
        let warp_to = self.pointer.leave();
        self.finish_leave(warp_to, now_us, send)
    }

    fn finish_leave(&mut self, warp_to: Option<Point>, now_us: u64, send: Send) -> Outcome {
        self.keys_buf.clear();
        self.keymap.leave(&mut self.keys_buf);
        self.push_keys();
        for button in [
            Button::Left,
            Button::Right,
            Button::Middle,
            Button::Back,
            Button::Forward,
        ] {
            if self.remote_buttons & button.mask() != 0 {
                self.push(Action::Button { button, down: false });
            }
        }
        self.remote_buttons = 0;
        self.push(Action::Leave);
        self.send_frame(now_us, true, Dest::Peer, send);
        Outcome {
            swallow: true,
            transition: Some(Transition::Left { warp_to }),
            ..Outcome::default()
        }
    }

    fn abandon_remote(&mut self) -> Outcome {
        if !self.pointer.is_remote() {
            return Outcome::default();
        }
        let warp_to = self.pointer.leave();
        self.keys_buf.clear();
        self.keymap.leave(&mut self.keys_buf);
        self.remote_buttons = 0;
        Outcome {
            transition: Some(Transition::Left { warp_to }),
            ..Outcome::default()
        }
    }

    fn send_frame(&mut self, now_us: u64, want_reply: bool, dest: Dest, send: Send) {
        let pointer = self.snapshot();
        let active = self.pointer.is_remote();
        let Some(link) = self.link.as_mut() else {
            return;
        };
        let frame = Frame::Host(HostFrame {
            active,
            partial: link.queue.len() > MAX_EVENTS_PER_FRAME,
            want_reply: want_reply || !link.queue.is_empty(),
            stamp_ms: stamp_ms(now_us),
            pointer,
            first_seq: link.first_seq,
            events: link.queue.iter().take(MAX_EVENTS_PER_FRAME).copied().collect(),
        });
        frame.encode(&mut self.frame_buf);
        if link
            .transport
            .seal(link.session_id, &self.frame_buf, &mut self.packet_buf)
            .is_ok()
        {
            send(dest, &self.packet_buf);
            link.last_send_us = now_us;
            self.frames_sent += 1;
        }
    }

    fn on_hello(&mut self, now_us: u64, hello_id: u32, noise: &[u8], send: Send) {
        let Ok(session_id) = crypto::random_u32() else {
            return;
        };
        let taken = self.link.as_ref().is_some_and(|l| l.session_id == session_id)
            || self.pending.iter().any(|p| p.session_id == session_id);
        if taken {
            return;
        }
        let Ok(response) = crypto::respond(&self.psk, noise, &session_id.to_le_bytes()) else {
            self.rejected_handshakes += 1;
            return;
        };
        if self.pending.len() >= MAX_PENDING {
            self.pending.remove(0);
        }
        self.pending.push(Pending {
            session_id,
            transport: response.transport,
            created_us: now_us,
        });
        send(
            Dest::Reply,
            &Datagram::Welcome {
                hello_id,
                noise: &response.reply,
            }
            .encode_handshake(),
        );
    }

    fn on_data(&mut self, now_us: u64, session_id: u32, counter: u64, ciphertext: &[u8], send: Send) -> Outcome {
        let mut outcome = Outcome::default();
        let plaintext = match self.link.as_mut().filter(|l| l.session_id == session_id) {
            Some(link) => link.transport.open(counter, ciphertext),
            None => {
                let Some(index) = self.pending.iter().position(|p| p.session_id == session_id) else {
                    return outcome;
                };
                let opened = self
                    .pending
                    .get_mut(index)
                    .map(|p| p.transport.open(counter, ciphertext));
                let Some(Ok(plaintext)) = opened else {
                    return outcome;
                };
                let pending = self.pending.remove(index);
                self.pending.clear();
                outcome = self.abandon_remote();
                self.link = Some(Link {
                    session_id: pending.session_id,
                    transport: pending.transport,
                    screen: Screen::default(),
                    inject_blocked: false,
                    queue: VecDeque::new(),
                    first_seq: 1,
                    last_send_us: now_us,
                    last_recv_us: now_us,
                    srtt_us: None,
                });
                self.handle_agent_frame(now_us, &plaintext);
                self.send_frame(now_us, true, Dest::Reply, send);
                outcome.peer_authenticated = true;
                return outcome;
            }
        };
        if let Ok(plaintext) = plaintext {
            self.handle_agent_frame(now_us, &plaintext);
            outcome.peer_authenticated = true;
        }
        outcome
    }

    fn handle_agent_frame(&mut self, now_us: u64, plaintext: &[u8]) {
        let (Ok(Frame::Agent(frame)), Some(link)) = (Frame::decode(plaintext), self.link.as_mut()) else {
            return;
        };
        let screen_changed = link.screen != frame.screen;
        link.on_agent_frame(now_us, &frame);
        if screen_changed {
            self.pointer.update_screen(frame.screen);
        }
    }
}
