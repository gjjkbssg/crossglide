use std::io::ErrorKind;
use std::net::{Ipv4Addr, SocketAddr, ToSocketAddrs, UdpSocket};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crossglide_core::link::Dest;

use crate::logger::warning;

pub const MAX_DATAGRAM: usize = 2048;
const SEND_ERROR_REPORT_SECS: u64 = 5;

pub fn local_ipv4() -> Vec<(Ipv4Addr, Ipv4Addr)> {
    if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter(|interface| !interface.is_loopback())
        .filter_map(|interface| match interface.addr {
            if_addrs::IfAddr::V4(v4) => Some((v4.ip, v4.netmask)),
            if_addrs::IfAddr::V6(_) => None,
        })
        .collect()
}

pub fn broadcast_targets(port: u16) -> Vec<SocketAddr> {
    let mut targets = vec![SocketAddr::from((Ipv4Addr::BROADCAST, port))];
    for (ip, netmask) in local_ipv4() {
        let directed = Ipv4Addr::from(u32::from(ip) | !u32::from(netmask));
        let target = SocketAddr::from((directed, port));
        if !targets.contains(&target) {
            targets.push(target);
        }
    }
    targets
}

pub fn resolve(host: &str, default_port: u16) -> Result<SocketAddr, String> {
    let with_port = if host.parse::<SocketAddr>().is_ok() {
        host.to_owned()
    } else {
        format!("{host}:{default_port}")
    };
    with_port
        .to_socket_addrs()
        .map_err(|e| format!("cannot resolve `{host}`: {e}"))?
        .find(SocketAddr::is_ipv4)
        .ok_or_else(|| format!("`{host}` has no IPv4 address"))
}

fn send(socket: &UdpSocket, bytes: &[u8], target: SocketAddr) {
    static LAST_REPORT_SECS: AtomicU64 = AtomicU64::new(0);
    let Err(error) = socket.send_to(bytes, target) else {
        return;
    };
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let last = LAST_REPORT_SECS.load(Ordering::Relaxed);
    if now.saturating_sub(last) < SEND_ERROR_REPORT_SECS
        || LAST_REPORT_SECS
            .compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed)
            .is_err()
    {
        return;
    }
    let hint = if cfg!(target_os = "macos") && error.kind() == ErrorKind::HostUnreachable {
        " (allow the app running crossglide under System Settings > Privacy & Security > Local Network)"
    } else {
        ""
    };
    warning!("cannot send to {target}: {error}{hint}");
}

pub fn route(
    socket: &UdpSocket,
    dest: Dest,
    bytes: &[u8],
    reply_to: Option<SocketAddr>,
    peer: Option<SocketAddr>,
    discover: &[SocketAddr],
) {
    let single = match dest {
        Dest::Reply => reply_to,
        Dest::Peer => peer,
        Dest::Discover => {
            for target in discover {
                let _ = socket.send_to(bytes, target);
            }
            None
        }
    };
    if let Some(target) = single {
        send(socket, bytes, target);
    }
}
