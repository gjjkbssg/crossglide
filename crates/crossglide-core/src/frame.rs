use crate::keys::{Button, Key};
use crate::wire::{Put, Reader, WireError};

pub const MAX_EVENTS_PER_FRAME: usize = 48;

const KIND_HOST: u8 = 1;
const KIND_AGENT: u8 = 2;

const HOST_ACTIVE: u8 = 1 << 0;
const HOST_PARTIAL: u8 = 1 << 1;
const HOST_WANT_REPLY: u8 = 1 << 2;

const AGENT_INJECT_BLOCKED: u8 = 1 << 0;
const AGENT_HAS_ECHO: u8 = 1 << 1;

const TAG_ENTER: u8 = 1;
const TAG_LEAVE: u8 = 2;
const TAG_KEY_DOWN: u8 = 3;
const TAG_KEY_UP: u8 = 4;
const TAG_BUTTON_DOWN: u8 = 5;
const TAG_BUTTON_UP: u8 = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Pointer {
    pub x: i32,
    pub y: i32,
    pub wheel_v: i32,
    pub wheel_h: i32,
}

impl Pointer {
    fn encode(&self, out: &mut Vec<u8>) {
        out.put_i32(self.x);
        out.put_i32(self.y);
        out.put_i32(self.wheel_v);
        out.put_i32(self.wheel_h);
    }

    fn decode(r: &mut Reader<'_>) -> Result<Self, WireError> {
        Ok(Self {
            x: r.i32()?,
            y: r.i32()?,
            wheel_v: r.i32()?,
            wheel_h: r.i32()?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Enter,
    Leave,
    Key { key: Key, down: bool },
    Button { button: Button, down: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Event {
    pub at: Pointer,
    pub action: Action,
}

impl Event {
    fn encode(&self, out: &mut Vec<u8>) {
        let tag = match self.action {
            Action::Enter => TAG_ENTER,
            Action::Leave => TAG_LEAVE,
            Action::Key { down: true, .. } => TAG_KEY_DOWN,
            Action::Key { down: false, .. } => TAG_KEY_UP,
            Action::Button { down: true, .. } => TAG_BUTTON_DOWN,
            Action::Button { down: false, .. } => TAG_BUTTON_UP,
        };
        out.put_u8(tag);
        self.at.encode(out);
        match self.action {
            Action::Enter | Action::Leave => {}
            Action::Key { key, .. } => out.put_u16(key.0),
            Action::Button { button, .. } => out.put_u8(button as u8),
        }
    }

    fn decode(r: &mut Reader<'_>) -> Result<Self, WireError> {
        let tag = r.u8()?;
        let at = Pointer::decode(r)?;
        let action = match tag {
            TAG_ENTER => Action::Enter,
            TAG_LEAVE => Action::Leave,
            TAG_KEY_DOWN | TAG_KEY_UP => Action::Key {
                key: Key(r.u16()?),
                down: tag == TAG_KEY_DOWN,
            },
            TAG_BUTTON_DOWN | TAG_BUTTON_UP => Action::Button {
                button: Button::from_u8(r.u8()?).ok_or(WireError::Invalid)?,
                down: tag == TAG_BUTTON_DOWN,
            },
            _ => return Err(WireError::Invalid),
        };
        Ok(Self { at, action })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HostFrame {
    pub active: bool,
    pub partial: bool,
    pub want_reply: bool,
    pub stamp_ms: u32,
    pub pointer: Pointer,
    pub first_seq: u32,
    pub events: Vec<Event>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Screen {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    pub scale_permille: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Echo {
    pub stamp_ms: u32,
    pub hold_ms: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AgentFrame {
    pub inject_blocked: bool,
    pub ack: u32,
    pub echo: Option<Echo>,
    pub screen: Screen,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Frame {
    Host(HostFrame),
    Agent(AgentFrame),
}

impl Frame {
    pub fn encode(&self, out: &mut Vec<u8>) {
        out.clear();
        match self {
            Self::Host(f) => {
                out.put_u8(KIND_HOST);
                let mut flags = 0;
                if f.active {
                    flags |= HOST_ACTIVE;
                }
                if f.partial {
                    flags |= HOST_PARTIAL;
                }
                if f.want_reply {
                    flags |= HOST_WANT_REPLY;
                }
                out.put_u8(flags);
                out.put_u32(f.stamp_ms);
                f.pointer.encode(out);
                out.put_u32(f.first_seq);
                let events = f.events.get(..MAX_EVENTS_PER_FRAME).unwrap_or(&f.events);
                out.put_u8(events.len() as u8);
                for event in events {
                    event.encode(out);
                }
            }
            Self::Agent(f) => {
                out.put_u8(KIND_AGENT);
                let mut flags = 0;
                if f.inject_blocked {
                    flags |= AGENT_INJECT_BLOCKED;
                }
                if f.echo.is_some() {
                    flags |= AGENT_HAS_ECHO;
                }
                out.put_u8(flags);
                out.put_u32(f.ack);
                let echo = f.echo.unwrap_or(Echo {
                    stamp_ms: 0,
                    hold_ms: 0,
                });
                out.put_u32(echo.stamp_ms);
                out.put_u16(echo.hold_ms);
                out.put_i32(f.screen.x);
                out.put_i32(f.screen.y);
                out.put_u32(f.screen.w);
                out.put_u32(f.screen.h);
                out.put_u16(f.screen.scale_permille);
            }
        }
    }

    pub fn decode(buf: &[u8]) -> Result<Self, WireError> {
        let mut r = Reader::new(buf);
        let frame = match r.u8()? {
            KIND_HOST => {
                let flags = r.u8()?;
                let stamp_ms = r.u32()?;
                let pointer = Pointer::decode(&mut r)?;
                let first_seq = r.u32()?;
                let count = usize::from(r.u8()?);
                if count > MAX_EVENTS_PER_FRAME {
                    return Err(WireError::Invalid);
                }
                let events = (0..count).map(|_| Event::decode(&mut r)).collect::<Result<_, _>>()?;
                Self::Host(HostFrame {
                    active: flags & HOST_ACTIVE != 0,
                    partial: flags & HOST_PARTIAL != 0,
                    want_reply: flags & HOST_WANT_REPLY != 0,
                    stamp_ms,
                    pointer,
                    first_seq,
                    events,
                })
            }
            KIND_AGENT => {
                let flags = r.u8()?;
                let ack = r.u32()?;
                let echo = Echo {
                    stamp_ms: r.u32()?,
                    hold_ms: r.u16()?,
                };
                let screen = Screen {
                    x: r.i32()?,
                    y: r.i32()?,
                    w: r.u32()?,
                    h: r.u32()?,
                    scale_permille: r.u16()?,
                };
                Self::Agent(AgentFrame {
                    inject_blocked: flags & AGENT_INJECT_BLOCKED != 0,
                    ack,
                    echo: (flags & AGENT_HAS_ECHO != 0).then_some(echo),
                    screen,
                })
            }
            _ => return Err(WireError::Invalid),
        };
        r.finish()?;
        Ok(frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::PROTOCOL_VERSION;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    fn sample_host_frame() -> HostFrame {
        let at = Pointer {
            x: 100,
            y: -5,
            wheel_v: 240,
            wheel_h: -120,
        };
        HostFrame {
            active: true,
            partial: false,
            want_reply: true,
            stamp_ms: 0x0102_0304,
            pointer: Pointer {
                x: 640,
                y: 360,
                wheel_v: 360,
                wheel_h: -120,
            },
            first_seq: 7,
            events: vec![
                Event {
                    at,
                    action: Action::Enter,
                },
                Event {
                    at,
                    action: Action::Key {
                        key: Key::A,
                        down: true,
                    },
                },
                Event {
                    at,
                    action: Action::Key {
                        key: Key::A,
                        down: false,
                    },
                },
                Event {
                    at,
                    action: Action::Button {
                        button: Button::Left,
                        down: true,
                    },
                },
                Event {
                    at,
                    action: Action::Button {
                        button: Button::Left,
                        down: false,
                    },
                },
                Event {
                    at,
                    action: Action::Leave,
                },
            ],
        }
    }

    fn sample_agent_frame() -> AgentFrame {
        AgentFrame {
            inject_blocked: true,
            ack: 12,
            echo: Some(Echo {
                stamp_ms: 0x0A0B_0C0D,
                hold_ms: 3,
            }),
            screen: Screen {
                x: 0,
                y: 0,
                w: 1920,
                h: 1080,
                scale_permille: 1250,
            },
        }
    }

    #[test]
    fn frames_round_trip() {
        let mut buf = Vec::new();
        for frame in [Frame::Host(sample_host_frame()), Frame::Agent(sample_agent_frame())] {
            frame.encode(&mut buf);
            assert_eq!(Frame::decode(&buf).unwrap(), frame);
        }
        let no_echo = Frame::Agent(AgentFrame {
            echo: None,
            ..sample_agent_frame()
        });
        no_echo.encode(&mut buf);
        assert_eq!(Frame::decode(&buf).unwrap(), no_echo);
    }

    #[test]
    fn wire_format_is_pinned_to_the_protocol_version() {
        let mut buf = Vec::new();
        Frame::Agent(sample_agent_frame()).encode(&mut buf);
        let agent = hex(&buf);
        Frame::Host(HostFrame {
            events: sample_host_frame().events.into_iter().take(2).collect(),
            ..sample_host_frame()
        })
        .encode(&mut buf);
        let host = hex(&buf);
        assert_eq!(
            (PROTOCOL_VERSION, agent.as_str(), host.as_str()),
            (
                1,
                "02030c0000000d0c0b0a030000000000000000008007000038040000e204",
                "010504030201800200006801000068010000 88ffffff 07000000 02 \
                 01 64000000 fbffffff f0000000 88ffffff \
                 03 64000000 fbffffff f0000000 88ffffff 0400"
                    .replace(' ', "")
                    .as_str()
            ),
            "the wire format changed: bump PROTOCOL_VERSION and update these golden bytes together"
        );
    }

    #[test]
    fn malformed_frames_are_rejected() {
        let mut buf = Vec::new();
        Frame::Host(sample_host_frame()).encode(&mut buf);
        for len in 0..buf.len() {
            assert!(Frame::decode(&buf[..len]).is_err(), "truncation at {len} accepted");
        }
        let mut trailing = buf.clone();
        trailing.push(0);
        assert_eq!(Frame::decode(&trailing), Err(WireError::Invalid));
        assert_eq!(Frame::decode(&[9]), Err(WireError::Invalid));
        let mut bad_tag = buf.clone();
        bad_tag[27] = 0xEE;
        assert_eq!(Frame::decode(&bad_tag), Err(WireError::Invalid));
    }

    #[test]
    fn oversized_event_lists_are_truncated_on_encode() {
        let event = Event {
            at: Pointer::default(),
            action: Action::Enter,
        };
        let frame = Frame::Host(HostFrame {
            events: vec![event; MAX_EVENTS_PER_FRAME + 5],
            ..HostFrame::default()
        });
        let mut buf = Vec::new();
        frame.encode(&mut buf);
        match Frame::decode(&buf).unwrap() {
            Frame::Host(f) => assert_eq!(f.events.len(), MAX_EVENTS_PER_FRAME),
            Frame::Agent(_) => panic!("expected host frame"),
        }
    }
}
