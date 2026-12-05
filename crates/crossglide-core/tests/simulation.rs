#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use crossglide_core::agent::{AgentCore, Injector};
use crossglide_core::crypto::Psk;
use crossglide_core::frame::Screen;
use crossglide_core::host::{HostConfig, HostCore, Input, Outcome, Transition};
use crossglide_core::keys::{Button, Key};
use crossglide_core::pointer::Rect;

const STEP_US: u64 = 500;
const MS: u64 = 1_000;
const SECOND: u64 = 1_000_000;
const MAC: Rect = Rect {
    x: 0.0,
    y: 0.0,
    w: 1440.0,
    h: 900.0,
};
const WINDOWS: Screen = Screen {
    x: 0,
    y: 0,
    w: 1920,
    h: 1080,
    scale_permille: 1000,
};
const KEY_E: Key = Key(0x08);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Seen {
    at: (i32, i32),
    wheel: (i64, i64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    Key(Key, bool, Seen),
    Button(Button, bool, Seen),
}

struct Recorder {
    ops: Vec<Op>,
    at: (i32, i32),
    wheel: (i64, i64),
    moves: usize,
    accept: bool,
}

impl Recorder {
    fn new() -> Self {
        Self {
            ops: Vec::new(),
            at: (-1, -1),
            wheel: (0, 0),
            moves: 0,
            accept: true,
        }
    }

    fn seen(&self) -> Seen {
        Seen {
            at: self.at,
            wheel: self.wheel,
        }
    }

    fn keys(&self) -> Vec<(Key, bool)> {
        self.ops
            .iter()
            .filter_map(|op| {
                if let Op::Key(k, d, _) = op {
                    Some((*k, *d))
                } else {
                    None
                }
            })
            .collect()
    }
}

impl Injector for Recorder {
    fn move_to(&mut self, x: i32, y: i32) -> bool {
        self.at = (x, y);
        self.moves += 1;
        self.accept
    }

    fn wheel(&mut self, vertical: i32, horizontal: i32) -> bool {
        self.wheel.0 += i64::from(vertical);
        self.wheel.1 += i64::from(horizontal);
        self.accept
    }

    fn key(&mut self, key: Key, down: bool) -> bool {
        self.ops.push(Op::Key(key, down, self.seen()));
        self.accept
    }

    fn button(&mut self, button: Button, down: bool) -> bool {
        self.ops.push(Op::Button(button, down, self.seen()));
        self.accept
    }

    fn screen(&mut self) -> Screen {
        WINDOWS
    }
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn chance(&mut self, p: f64) -> bool {
        ((self.next() >> 11) as f64 / (1u64 << 53) as f64) < p
    }

    fn below(&mut self, n: u64) -> u64 {
        if n == 0 { 0 } else { self.next() % n }
    }

    fn between(&mut self, lo: i64, hi: i64) -> f64 {
        (lo + self.below((hi - lo + 1) as u64) as i64) as f64
    }
}

#[derive(Clone, Copy)]
struct Conditions {
    loss: f64,
    duplicate: f64,
    min_delay_us: u64,
    jitter_us: u64,
}

const PERFECT: Conditions = Conditions {
    loss: 0.0,
    duplicate: 0.0,
    min_delay_us: 0,
    jitter_us: 0,
};
const HOSTILE: Conditions = Conditions {
    loss: 0.3,
    duplicate: 0.1,
    min_delay_us: 0,
    jitter_us: 20 * MS,
};

type Queue = Vec<(u64, Vec<u8>)>;

struct Wire {
    rng: Rng,
    conditions: Conditions,
    blackout: bool,
    dropped: usize,
    to_agent: Queue,
    to_host: Queue,
    captured: Option<Vec<Vec<u8>>>,
}

impl Wire {
    fn transmit(&mut self, toward_agent: bool, now: u64, bytes: &[u8]) {
        if toward_agent && let Some(captured) = self.captured.as_mut() {
            captured.push(bytes.to_vec());
            return;
        }
        if self.blackout || self.rng.chance(self.conditions.loss) {
            self.dropped += 1;
            return;
        }
        let copies = if self.rng.chance(self.conditions.duplicate) {
            2
        } else {
            1
        };
        for _ in 0..copies {
            let at = now + self.conditions.min_delay_us + self.rng.below(self.conditions.jitter_us + 1);
            let queue = if toward_agent {
                &mut self.to_agent
            } else {
                &mut self.to_host
            };
            queue.push((at, bytes.to_vec()));
        }
    }

    fn due(queue: &mut Queue, now: u64) -> Vec<Vec<u8>> {
        let mut due: Vec<(u64, Vec<u8>)> = Vec::new();
        let mut index = 0;
        while index < queue.len() {
            if queue[index].0 <= now {
                due.push(queue.remove(index));
            } else {
                index += 1;
            }
        }
        due.sort_by_key(|(at, _)| *at);
        due.into_iter().map(|(_, bytes)| bytes).collect()
    }
}

struct Sim {
    now: u64,
    host: HostCore,
    agent: AgentCore,
    injector: Recorder,
    wire: Wire,
    transitions: Vec<Transition>,
}

impl Sim {
    fn new(conditions: Conditions, seed: u64) -> Self {
        let psk = Psk::generate().unwrap();
        Self::with_keys(psk.clone(), psk, conditions, seed)
    }

    fn with_keys(host_psk: Psk, agent_psk: Psk, conditions: Conditions, seed: u64) -> Self {
        let mut host = HostCore::new(host_psk, HostConfig::default());
        host.set_displays(vec![MAC]);
        Self {
            now: 0,
            host,
            agent: AgentCore::new(agent_psk),
            injector: Recorder::new(),
            wire: Wire {
                rng: Rng(seed),
                conditions,
                blackout: false,
                dropped: 0,
                to_agent: Vec::new(),
                to_host: Vec::new(),
                captured: None,
            },
            transitions: Vec::new(),
        }
    }

    fn input(&mut self, input: Input) -> Outcome {
        let Self {
            now,
            host,
            wire,
            transitions,
            ..
        } = self;
        let outcome = host.on_input(*now, input, &mut |_, bytes| wire.transmit(true, *now, bytes));
        transitions.extend(outcome.transition);
        outcome
    }

    fn deliver_to_agent(&mut self, packets: &[Vec<u8>]) {
        let Self {
            now,
            agent,
            injector,
            wire,
            ..
        } = self;
        for packet in packets {
            agent.on_datagram(*now, packet, injector, &mut |_, bytes| {
                wire.transmit(false, *now, bytes)
            });
        }
        agent.flush(*now, injector, &mut |_, bytes| wire.transmit(false, *now, bytes));
    }

    fn run(&mut self, duration_us: u64) {
        let end = self.now + duration_us;
        while self.now < end {
            self.now += STEP_US;
            let to_host = Wire::due(&mut self.wire.to_host, self.now);
            let to_agent = Wire::due(&mut self.wire.to_agent, self.now);
            {
                let Self {
                    now,
                    host,
                    wire,
                    transitions,
                    ..
                } = self;
                for packet in &to_host {
                    let outcome = host.on_datagram(*now, packet, &mut |_, bytes| wire.transmit(true, *now, bytes));
                    transitions.extend(outcome.transition);
                }
                let outcome = host.on_tick(*now, &mut |_, bytes| wire.transmit(true, *now, bytes));
                transitions.extend(outcome.transition);
            }
            if !to_agent.is_empty() {
                self.deliver_to_agent(&to_agent);
            }
            let Self {
                now,
                agent,
                injector,
                wire,
                ..
            } = self;
            agent.on_tick(*now, injector, &mut |_, bytes| wire.transmit(false, *now, bytes));
        }
    }

    fn connect(&mut self) {
        for _ in 0..60 {
            self.run(100 * MS);
            if self.host.status().screen == Some(WINDOWS) && self.agent.is_connected() {
                return;
            }
        }
        panic!("never connected");
    }

    fn enter(&mut self) {
        let outcome = self.input(Input::Move {
            x: 1439.0,
            y: 450.0,
            dx: 5.0,
            dy: 0.0,
        });
        assert!(
            matches!(outcome.transition, Some(Transition::Entered { .. })),
            "did not enter: {outcome:?}"
        );
        assert!(outcome.swallow);
    }

    fn tap(&mut self, key: Key) {
        self.input(Input::Key { key, down: true });
        self.input(Input::Key { key, down: false });
    }

    fn capture(&mut self, inputs: &[Input]) -> Vec<Vec<u8>> {
        self.wire.captured = Some(Vec::new());
        for input in inputs {
            self.input(*input);
        }
        self.wire.captured.take().unwrap()
    }
}

fn nudge(dx: f64) -> Input {
    Input::Move {
        x: 0.0,
        y: 0.0,
        dx,
        dy: 0.0,
    }
}

fn random_session(conditions: Conditions, script_seed: u64) -> Sim {
    let mut sim = Sim::new(conditions, 0x9E37_79B9_7F4A_7C15);
    sim.connect();
    sim.enter();
    sim.input(nudge(800.0));
    let mut rng = Rng(script_seed);
    let keys = [
        Key::A,
        Key::C,
        Key::TAB,
        Key::LEFT,
        Key::SPACE,
        Key::LEFT_GUI,
        Key::LEFT_SHIFT,
        Key::LEFT_ALT,
        KEY_E,
    ];
    let buttons = [Button::Left, Button::Right];
    let mut held_keys: Vec<Key> = Vec::new();
    let mut held_buttons: Vec<Button> = Vec::new();
    for _ in 0..600 {
        sim.run(rng.below(8) * STEP_US);
        match rng.below(100) {
            0..60 => {
                sim.input(Input::Move {
                    x: 0.0,
                    y: 0.0,
                    dx: rng.between(-20, 30),
                    dy: rng.between(-25, 25),
                });
            }
            60..78 => {
                let key = keys[rng.below(keys.len() as u64) as usize];
                let down = !held_keys.contains(&key);
                held_keys.retain(|k| *k != key);
                if down {
                    held_keys.push(key);
                }
                sim.input(Input::Key { key, down });
            }
            78..88 => {
                let button = buttons[rng.below(2) as usize];
                let down = !held_buttons.contains(&button);
                held_buttons.retain(|b| *b != button);
                if down {
                    held_buttons.push(button);
                }
                sim.input(Input::Button { button, down });
            }
            _ => {
                sim.input(Input::Scroll {
                    continuous: true,
                    dv: rng.between(-40, 40),
                    dh: rng.between(-5, 5),
                });
            }
        }
    }
    for key in held_keys {
        sim.input(Input::Key { key, down: false });
    }
    for button in held_buttons {
        sim.input(Input::Button { button, down: false });
    }
    sim.run(SECOND);
    sim
}

#[test]
fn a_hostile_network_injects_exactly_what_a_perfect_network_injects() {
    for script_seed in [1, 2, 3, 4, 5] {
        let perfect = random_session(PERFECT, script_seed);
        let hostile = random_session(HOSTILE, script_seed);
        assert!(
            hostile.wire.dropped > 100,
            "the hostile network barely dropped anything"
        );
        assert!(
            perfect.injector.ops.len() > 50,
            "script produced too few events to be meaningful"
        );
        assert!(perfect.injector.ops.iter().any(|op| matches!(op, Op::Button(..))));
        assert_eq!(
            hostile.injector.ops, perfect.injector.ops,
            "seed {script_seed}: discrete events diverged"
        );
        assert_eq!(
            hostile.injector.at, perfect.injector.at,
            "seed {script_seed}: final cursor position diverged"
        );
        assert_eq!(
            hostile.injector.wheel, perfect.injector.wheel,
            "seed {script_seed}: scroll totals diverged"
        );
        assert_eq!(hostile.transitions, perfect.transitions);
    }
}

#[test]
fn typing_arrives_translated_and_in_order() {
    let mut sim = Sim::new(PERFECT, 7);
    sim.connect();
    sim.enter();
    sim.input(Input::Key {
        key: Key::LEFT_GUI,
        down: true,
    });
    sim.tap(Key::C);
    sim.input(Input::Key {
        key: Key::LEFT_GUI,
        down: false,
    });
    sim.tap(Key::A);
    sim.run(50 * MS);
    assert_eq!(
        sim.injector.keys(),
        [
            (Key::LEFT_CTRL, true),
            (Key::C, true),
            (Key::C, false),
            (Key::LEFT_CTRL, false),
            (Key::A, true),
            (Key::A, false)
        ]
    );
}

#[test]
fn local_input_is_left_alone_until_the_cursor_crosses_the_edge() {
    let mut sim = Sim::new(PERFECT, 7);
    sim.connect();
    assert!(
        !sim.input(Input::Move {
            x: 700.0,
            y: 450.0,
            dx: 5.0,
            dy: 0.0
        })
        .swallow
    );
    assert!(
        !sim.input(Input::Key {
            key: Key::A,
            down: true
        })
        .swallow
    );
    assert!(
        !sim.input(Input::Button {
            button: Button::Left,
            down: true
        })
        .swallow
    );
    assert!(
        !sim.input(Input::Move {
            x: 1439.0,
            y: 450.0,
            dx: 5.0,
            dy: 0.0
        })
        .swallow,
        "entered mid-drag"
    );
    sim.input(Input::Button {
        button: Button::Left,
        down: false,
    });
    sim.run(50 * MS);
    assert!(sim.injector.ops.is_empty());
    assert_eq!(sim.injector.moves, 0);
    assert!(!sim.host.status().remote);
}

#[test]
fn modifiers_held_while_crossing_are_carried_over_and_released_on_return() {
    let mut sim = Sim::new(PERFECT, 7);
    sim.connect();
    sim.input(Input::Key {
        key: Key::LEFT_SHIFT,
        down: true,
    });
    sim.enter();
    sim.tap(Key::A);
    let outcome = sim.input(nudge(-50.0));
    assert!(matches!(
        outcome.transition,
        Some(Transition::Left { warp_to: Some(_) })
    ));
    sim.run(50 * MS);
    assert_eq!(
        sim.injector.keys(),
        [
            (Key::LEFT_SHIFT, true),
            (Key::A, true),
            (Key::A, false),
            (Key::LEFT_SHIFT, false)
        ]
    );
    assert!(!sim.agent.is_active());
}

#[test]
fn the_escape_chord_returns_control_to_the_mac() {
    let mut sim = Sim::new(PERFECT, 7);
    sim.connect();
    sim.enter();
    sim.input(Input::Button {
        button: Button::Left,
        down: true,
    });
    sim.input(Input::Key {
        key: Key::LEFT_CTRL,
        down: true,
    });
    sim.input(Input::Key {
        key: Key::LEFT_GUI,
        down: true,
    });
    let outcome = sim.input(Input::Key {
        key: Key::ESCAPE,
        down: true,
    });
    assert!(matches!(outcome.transition, Some(Transition::Left { .. })));
    sim.run(50 * MS);
    assert!(!sim.agent.is_active());
    assert_eq!(
        sim.injector.ops.last(),
        Some(&Op::Button(Button::Left, false, sim.injector.seen()))
    );
    assert!(!sim.injector.keys().contains(&(Key::ESCAPE, true)));
    let mut down: Vec<Key> = Vec::new();
    for (key, pressed) in sim.injector.keys() {
        down.retain(|k| *k != key);
        if pressed {
            down.push(key);
        }
    }
    assert!(down.is_empty(), "keys left down after escape: {down:?}");
}

#[test]
fn a_dead_link_releases_held_input_and_control_resumes_after_it_heals() {
    let mut sim = Sim::new(PERFECT, 7);
    sim.connect();
    sim.enter();
    sim.input(Input::Key {
        key: Key::A,
        down: true,
    });
    sim.input(Input::Button {
        button: Button::Left,
        down: true,
    });
    sim.run(50 * MS);
    assert_eq!(sim.injector.keys(), [(Key::A, true)]);

    sim.wire.blackout = true;
    sim.run(3 * SECOND);
    assert_eq!(sim.injector.keys(), [(Key::A, true), (Key::A, false)]);
    assert!(matches!(
        sim.injector.ops.last(),
        Some(Op::Button(Button::Left, false, _))
    ));
    assert!(!sim.agent.is_connected());
    assert!(!sim.host.status().connected);
    assert!(matches!(sim.transitions.last(), Some(Transition::Left { .. })));

    sim.wire.blackout = false;
    sim.connect();
    sim.input(Input::Key {
        key: Key::A,
        down: false,
    });
    sim.input(Input::Button {
        button: Button::Left,
        down: false,
    });
    sim.enter();
    sim.tap(Key::C);
    sim.run(50 * MS);
    assert_eq!(
        sim.injector.keys(),
        [(Key::A, true), (Key::A, false), (Key::C, true), (Key::C, false)]
    );
}

#[test]
fn a_restarted_agent_is_adopted_and_the_mac_regains_its_cursor() {
    let psk = Psk::generate().unwrap();
    let mut sim = Sim::with_keys(psk.clone(), psk.clone(), PERFECT, 7);
    sim.connect();
    sim.enter();
    sim.run(50 * MS);

    sim.agent = AgentCore::new(psk);
    sim.injector = Recorder::new();
    sim.run(SECOND);
    assert!(matches!(sim.transitions.last(), Some(Transition::Left { .. })));
    assert!(sim.agent.is_connected() && sim.host.status().connected);

    sim.enter();
    sim.tap(Key::A);
    sim.run(50 * MS);
    assert_eq!(sim.injector.keys(), [(Key::A, true), (Key::A, false)]);
}

#[test]
fn a_peer_with_the_wrong_key_never_connects() {
    let mut sim = Sim::with_keys(Psk::generate().unwrap(), Psk::generate().unwrap(), PERFECT, 7);
    sim.run(3 * SECOND);
    assert!(!sim.host.status().connected);
    assert!(!sim.agent.is_connected());
    assert!(sim.host.status().rejected_handshakes > 0);
}

#[test]
fn a_late_stale_frame_never_drags_the_cursor_backwards() {
    let mut sim = Sim::new(PERFECT, 7);
    sim.connect();
    sim.enter();
    sim.run(50 * MS);
    let packets = sim.capture(&[nudge(100.0), nudge(100.0)]);
    assert_eq!(packets.len(), 2);
    sim.deliver_to_agent(&packets[1..]);
    assert_eq!(sim.injector.at, (200, 540));
    let moves = sim.injector.moves;
    sim.deliver_to_agent(&packets[..1]);
    assert_eq!(sim.injector.at, (200, 540));
    assert_eq!(sim.injector.moves, moves);
}

#[test]
fn a_backlog_of_motion_is_collapsed_into_one_cursor_update() {
    let mut sim = Sim::new(PERFECT, 7);
    sim.connect();
    sim.enter();
    sim.run(50 * MS);
    let moves = sim.injector.moves;
    let packets = sim.capture(&[nudge(10.0); 25]);
    sim.deliver_to_agent(&packets);
    assert_eq!(sim.injector.moves, moves + 1);
    assert_eq!(sim.injector.at, (250, 540));
}

#[test]
fn a_click_lands_where_it_was_made_even_if_its_packet_is_lost() {
    let mut sim = Sim::new(PERFECT, 7);
    sim.connect();
    sim.enter();
    sim.run(50 * MS);
    let lost = sim.capture(&[
        nudge(300.0),
        Input::Button {
            button: Button::Left,
            down: true,
        },
        Input::Button {
            button: Button::Left,
            down: false,
        },
        nudge(400.0),
    ]);
    assert_eq!(lost.len(), 4);
    sim.run(100 * MS);
    assert!(sim.host.status().retransmits > 0);
    let clicked_at = Seen {
        at: (300, 540),
        wheel: (0, 0),
    };
    assert_eq!(
        sim.injector.ops,
        [
            Op::Button(Button::Left, true, clicked_at),
            Op::Button(Button::Left, false, clicked_at)
        ]
    );
    assert_eq!(sim.injector.at, (700, 540));
}

#[test]
fn rejected_injection_is_reported_back_to_the_mac() {
    let mut sim = Sim::new(PERFECT, 7);
    sim.connect();
    sim.enter();
    sim.run(50 * MS);
    assert!(!sim.host.status().inject_blocked);
    sim.injector.accept = false;
    sim.tap(Key::A);
    sim.run(50 * MS);
    assert!(sim.host.status().inject_blocked);
    sim.injector.accept = true;
    sim.run(2 * SECOND);
    assert!(!sim.host.status().inject_blocked);
}

#[test]
fn round_trip_time_is_measured() {
    let conditions = Conditions {
        min_delay_us: 5 * MS,
        ..PERFECT
    };
    let mut sim = Sim::new(conditions, 7);
    sim.connect();
    sim.run(2 * SECOND);
    let rtt = sim.host.status().rtt_us.expect("no rtt estimate");
    assert!(
        (9 * MS..=12 * MS).contains(&rtt),
        "rtt estimate {rtt}us for a 10ms round trip"
    );
}
