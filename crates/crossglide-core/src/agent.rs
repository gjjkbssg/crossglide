use crate::crypto::{self, Datagram, Initiator, Psk, Transport};
use crate::frame::{Action, AgentFrame, Echo, Event, Frame, HostFrame, Pointer, Screen};
use crate::keys::{Button, Key};
use crate::link::{AGENT_KEEPALIVE_US, Dest, HELLO_INTERVAL_US, LINK_TIMEOUT_US, Send};

const BLOCKED_REPORT_US: u64 = 1_000_000;
const BUTTONS: [Button; 5] = [
    Button::Left,
    Button::Right,
    Button::Middle,
    Button::Back,
    Button::Forward,
];

pub trait Injector {
    fn move_to(&mut self, x: i32, y: i32) -> bool;
    fn wheel(&mut self, vertical: i32, horizontal: i32) -> bool;
    fn key(&mut self, key: Key, down: bool) -> bool;
    fn button(&mut self, button: Button, down: bool) -> bool;
    fn screen(&mut self) -> Screen;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AgentOutcome {
    pub host_authenticated: bool,
}

struct Hello {
    id: u32,
    initiator: Initiator,
    sent_us: u64,
}

struct Link {
    session_id: u32,
    transport: Transport,
    last_recv_us: u64,
    last_send_us: u64,
    next_expected: u32,
    newest_counter: Option<u64>,
    host_stamp: Option<(u32, u64)>,
    pending: Option<Pointer>,
    actual: Pointer,
    active: bool,
    held_keys: Vec<Key>,
    held_buttons: u8,
    reply_due: bool,
    blocked_until_us: u64,
}

impl Link {
    fn note(&mut self, now_us: u64, injected: bool) {
        if !injected {
            self.blocked_until_us = now_us + BLOCKED_REPORT_US;
        }
    }

    fn sync(&mut self, now_us: u64, to: Pointer, inj: &mut dyn Injector) {
        if (to.x, to.y) != (self.actual.x, self.actual.y) {
            let ok = inj.move_to(to.x, to.y);
            self.note(now_us, ok);
        }
        let vertical = to.wheel_v.wrapping_sub(self.actual.wheel_v);
        let horizontal = to.wheel_h.wrapping_sub(self.actual.wheel_h);
        if vertical != 0 || horizontal != 0 {
            let ok = inj.wheel(vertical, horizontal);
            self.note(now_us, ok);
        }
        self.actual = to;
    }

    fn release_all(&mut self, inj: &mut dyn Injector) {
        while let Some(key) = self.held_keys.pop() {
            inj.key(key, false);
        }
        for button in BUTTONS {
            if self.held_buttons & button.mask() != 0 {
                inj.button(button, false);
            }
        }
        self.held_buttons = 0;
    }

    fn apply(&mut self, now_us: u64, event: &Event, inj: &mut dyn Injector) {
        match event.action {
            Action::Enter => {
                self.active = true;
                self.pending = None;
                self.actual = event.at;
                let ok = inj.move_to(event.at.x, event.at.y);
                self.note(now_us, ok);
            }
            Action::Leave => {
                self.release_all(inj);
                self.active = false;
                self.pending = None;
            }
            Action::Key { key, down } if self.active => {
                self.sync(now_us, event.at, inj);
                let ok = inj.key(key, down);
                self.note(now_us, ok);
                self.held_keys.retain(|k| *k != key);
                if down {
                    self.held_keys.push(key);
                }
            }
            Action::Button { button, down } if self.active => {
                self.sync(now_us, event.at, inj);
                let ok = inj.button(button, down);
                self.note(now_us, ok);
                self.held_buttons = if down {
                    self.held_buttons | button.mask()
                } else {
                    self.held_buttons & !button.mask()
                };
            }
            Action::Key { .. } | Action::Button { .. } => {}
        }
    }

    fn on_frame(&mut self, now_us: u64, counter: u64, frame: &HostFrame, inj: &mut dyn Injector) {
        self.last_recv_us = now_us;
        let newest = self.newest_counter.is_none_or(|c| counter > c);
        if newest {
            self.newest_counter = Some(counter);
            self.host_stamp = Some((frame.stamp_ms, now_us));
        }
        let mut delivered = false;
        let mut seq = frame.first_seq;
        for event in &frame.events {
            if seq == self.next_expected {
                self.apply(now_us, event, inj);
                self.next_expected = self.next_expected.wrapping_add(1);
                delivered = true;
            }
            seq = seq.wrapping_add(1);
        }
        let caught_up = !frame.partial && self.next_expected >= seq;
        if newest && caught_up {
            self.pending = (frame.active && self.active).then_some(frame.pointer);
        }
        self.reply_due |= frame.want_reply || delivered;
    }
}

pub struct AgentCore {
    psk: Psk,
    hello: Option<Hello>,
    link: Option<Link>,
    frame_buf: Vec<u8>,
    packet_buf: Vec<u8>,
}

impl AgentCore {
    pub fn new(psk: Psk) -> Self {
        Self {
            psk,
            hello: None,
            link: None,
            frame_buf: Vec::new(),
            packet_buf: Vec::new(),
        }
    }

    pub fn is_connected(&self) -> bool {
        self.link.is_some()
    }

    pub fn is_active(&self) -> bool {
        self.link.as_ref().is_some_and(|l| l.active)
    }

    pub fn on_datagram(&mut self, now_us: u64, data: &[u8], inj: &mut dyn Injector, send: Send) -> AgentOutcome {
        match Datagram::parse(data) {
            Ok(Datagram::Welcome { hello_id, noise }) if self.hello.as_ref().is_some_and(|h| h.id == hello_id) => {
                let Some(hello) = self.hello.take() else {
                    return AgentOutcome::default();
                };
                let Ok((transport, payload)) = hello.initiator.finish(noise) else {
                    return AgentOutcome::default();
                };
                let Ok(session_id) = <[u8; 4]>::try_from(payload.as_slice()).map(u32::from_le_bytes) else {
                    return AgentOutcome::default();
                };
                self.link = Some(Link {
                    session_id,
                    transport,
                    last_recv_us: now_us,
                    last_send_us: now_us,
                    next_expected: 1,
                    newest_counter: None,
                    host_stamp: None,
                    pending: None,
                    actual: Pointer::default(),
                    active: false,
                    held_keys: Vec::new(),
                    held_buttons: 0,
                    reply_due: false,
                    blocked_until_us: 0,
                });
                self.send_frame(now_us, Dest::Reply, inj, send);
                AgentOutcome {
                    host_authenticated: true,
                }
            }
            Ok(Datagram::Data {
                session_id,
                counter,
                ciphertext,
            }) => {
                let Some(link) = self.link.as_mut().filter(|l| l.session_id == session_id) else {
                    return AgentOutcome::default();
                };
                let Ok(plaintext) = link.transport.open(counter, ciphertext) else {
                    return AgentOutcome::default();
                };
                if let Ok(Frame::Host(frame)) = Frame::decode(&plaintext) {
                    link.on_frame(now_us, counter, &frame, inj);
                }
                AgentOutcome::default()
            }
            _ => AgentOutcome::default(),
        }
    }

    pub fn flush(&mut self, now_us: u64, inj: &mut dyn Injector, send: Send) {
        let Some(link) = self.link.as_mut() else {
            return;
        };
        if let Some(pointer) = link.pending.take() {
            link.sync(now_us, pointer, inj);
        }
        if link.reply_due {
            self.send_frame(now_us, Dest::Peer, inj, send);
        }
    }

    pub fn on_tick(&mut self, now_us: u64, inj: &mut dyn Injector, send: Send) {
        match self.link.as_mut() {
            Some(link) if now_us.saturating_sub(link.last_recv_us) > LINK_TIMEOUT_US => {
                link.release_all(inj);
                self.link = None;
            }
            Some(link) => {
                if now_us.saturating_sub(link.last_send_us) >= AGENT_KEEPALIVE_US {
                    self.send_frame(now_us, Dest::Peer, inj, send);
                }
                return;
            }
            None => {}
        }
        if self
            .hello
            .as_ref()
            .is_some_and(|h| now_us.saturating_sub(h.sent_us) < HELLO_INTERVAL_US)
        {
            return;
        }
        let (Ok(id), Ok((initiator, noise))) = (crypto::random_u32(), Initiator::start(&self.psk, &[])) else {
            return;
        };
        send(
            Dest::Discover,
            &Datagram::Hello {
                hello_id: id,
                noise: &noise,
            }
            .encode_handshake(),
        );
        self.hello = Some(Hello {
            id,
            initiator,
            sent_us: now_us,
        });
    }

    pub fn release_all(&mut self, inj: &mut dyn Injector) {
        if let Some(link) = self.link.as_mut() {
            link.release_all(inj);
        }
    }

    fn send_frame(&mut self, now_us: u64, dest: Dest, inj: &mut dyn Injector, send: Send) {
        let Some(link) = self.link.as_mut() else {
            return;
        };
        let frame = Frame::Agent(AgentFrame {
            inject_blocked: now_us < link.blocked_until_us,
            ack: link.next_expected.wrapping_sub(1),
            echo: link.host_stamp.map(|(stamp_ms, received_us)| Echo {
                stamp_ms,
                hold_ms: (now_us.saturating_sub(received_us) / 1000).min(u64::from(u16::MAX)) as u16,
            }),
            screen: inj.screen(),
        });
        frame.encode(&mut self.frame_buf);
        if link
            .transport
            .seal(link.session_id, &self.frame_buf, &mut self.packet_buf)
            .is_ok()
        {
            send(dest, &self.packet_buf);
            link.last_send_us = now_us;
            link.reply_due = false;
        }
    }
}
