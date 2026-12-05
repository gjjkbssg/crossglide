#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dest {
    Reply,
    Peer,
    Discover,
}

pub type Send<'a> = &'a mut dyn FnMut(Dest, &[u8]);

pub const LINK_TIMEOUT_US: u64 = 2_000_000;
pub const HEARTBEAT_ACTIVE_US: u64 = 50_000;
pub const HEARTBEAT_IDLE_US: u64 = 250_000;
pub const AGENT_KEEPALIVE_US: u64 = 250_000;
pub const HELLO_INTERVAL_US: u64 = 500_000;
pub const RTO_INITIAL_US: u64 = 10_000;
pub const RTO_MIN_US: u64 = 4_000;
pub const RTO_MAX_US: u64 = 50_000;

pub fn stamp_ms(now_us: u64) -> u32 {
    (now_us / 1000) as u32
}
