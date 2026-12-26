//! OpenVPN in user space: a client of the protocol, with no `openvpn` binary and no TUN device. No
//! Rust implementation exists to build on, so the protocol is here, on rustls and aws-lc-rs: TLS control
//! channel with tls-auth or tls-crypt, key method 2, pushed options, AEAD data channel, rekeying,
//! over UDP or TCP. Legacy CBC ciphers, tap and tls-crypt-v2 are refused (see `config`).

mod config;
mod control;
mod data;

use std::net::{IpAddr, Ipv6Addr};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub use config::Config;
use config::Remote;
use control::{Control, Event};
use data::{Cipher, Data, Framing, OP_DATA_V1, OP_DATA_V2, PID_LIMIT, PING};
use ipnet::{IpNet, Ipv4Net};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::tcp::OwnedWriteHalf;
use tokio::net::{TcpStream, UdpSocket};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use super::{Backup, FALLBACK_DNS, Params, Pipe, SILENT, VpnError};

/// Inner packets stay small enough that the tunnel's own headers never fragment on a 1500 path.
const MTU: usize = 1400;
/// Time for one server to get as far as an answer, and for a whole connection.
const FIRST_ANSWER: Duration = Duration::from_secs(8);
const CONNECT_LIMIT: Duration = Duration::from_secs(20);
const TCP_CONNECT: Duration = Duration::from_secs(8);
const TICK: Duration = Duration::from_millis(250);
const PUSH_RETRY: Duration = Duration::from_secs(3);
const REKEY_LIMIT: Duration = Duration::from_secs(60);
/// Defaults for a server that does not push them.
const PING_EVERY: Duration = Duration::from_secs(10);
const PING_DEAD: Duration = Duration::from_secs(60);
/// The longest packet a server can send over either transport.
const DATAGRAM: usize = 65_535;

/// What the server pushed.
#[derive(Debug, Default)]
struct Pushed {
    addresses: Vec<IpNet>,
    dns: Vec<IpAddr>,
    peer_id: Option<u32>,
    cipher: Option<Cipher>,
    ekm: bool,
    framing: Option<Framing>,
    ping: Option<Duration>,
    dead_after: Option<Duration>,
    token: Option<String>,
}

fn prefix_of(mask: std::net::Ipv4Addr) -> Option<u8> {
    let bits = u32::from(mask);
    (bits.leading_ones() + bits.trailing_zeros() == u32::BITS).then(|| u8::try_from(bits.leading_ones()).ok()).flatten()
}

fn seconds(value: Option<&str>) -> Option<Duration> {
    value?.parse().ok().filter(|s| (1..=86_400).contains(s)).map(Duration::from_secs)
}

impl Pushed {
    fn parse(text: &str) -> Self {
        let mut out = Self::default();
        for option in text.split(',') {
            let mut words = option.split_whitespace();
            let Some(name) = words.next() else { continue };
            let first = words.next();
            let second = words.next();
            match name {
                // `local mask` on a subnet; `local peer` on a point-to-point link.
                "ifconfig" => {
                    let ip = first.and_then(|v| v.parse().ok());
                    let mask =
                        second.and_then(|v| v.parse().ok()).filter(|m: &std::net::Ipv4Addr| m.octets()[0] == 255);
                    let prefix = mask.and_then(prefix_of).unwrap_or(32);
                    out.addresses.extend(ip.and_then(|ip| Ipv4Net::new(ip, prefix).ok()).map(IpNet::V4));
                }
                "ifconfig-ipv6" => {
                    if let Some(net) = first.and_then(|v| v.parse::<IpNet>().ok()) {
                        out.addresses.push(net);
                    } else {
                        let ip = first.and_then(|v| v.parse::<Ipv6Addr>().ok());
                        out.addresses.extend(ip.map(|ip| IpNet::from(IpAddr::V6(ip))));
                    }
                }
                "dhcp-option" if matches!(first, Some("DNS" | "DNS6")) => {
                    out.dns.extend(second.and_then(|v| v.parse::<IpAddr>().ok()));
                }
                // OpenVPN 2.6: `dns server 0 address 10.8.0.1`.
                "dns" if first == Some("server") => {
                    let rest: Vec<&str> = words.collect();
                    if let Some(("address", list)) = rest.split_first().map(|(a, l)| (*a, l)) {
                        out.dns.extend(list.iter().filter_map(|v| v.parse::<IpAddr>().ok()));
                    }
                }
                "peer-id" => out.peer_id = first.and_then(|v| v.parse().ok()),
                "cipher" => out.cipher = first.and_then(Cipher::parse),
                "key-derivation" => out.ekm |= first == Some("tls-ekm"),
                "protocol-flags" => {
                    out.ekm |= first == Some("tls-ekm") || second == Some("tls-ekm") || words.any(|w| w == "tls-ekm");
                }
                "comp-lzo" => out.framing = Some(Framing::Lzo),
                "compress" => {
                    out.framing = Some(match first {
                        Some("stub-v2" | "lz4-v2") => Framing::V2,
                        _ => Framing::Swap,
                    });
                }
                "ping" => out.ping = seconds(first),
                "ping-restart" => out.dead_after = seconds(first),
                "auth-token" => out.token = first.map(str::to_owned),
                _ => {}
            }
        }
        out
    }
}

/// A connected transport. Reading is a task of its own, as a TCP read cannot be dropped halfway.
struct Link {
    write: Write,
    read: mpsc::Receiver<Vec<u8>>,
    reader: JoinHandle<()>,
}

enum Write {
    Udp(Arc<UdpSocket>),
    Tcp(OwnedWriteHalf),
}

impl Drop for Link {
    fn drop(&mut self) {
        self.reader.abort();
    }
}

impl Link {
    async fn open(remote: &Remote) -> Result<Self, VpnError> {
        let address = (remote.host.as_str(), remote.port);
        let (tx, read) = mpsc::channel(super::QUEUE);
        if remote.tcp {
            let tcp = tokio::time::timeout(TCP_CONNECT, TcpStream::connect(address))
                .await
                .map_err(|_| VpnError::Unreachable)?
                .map_err(|_| VpnError::Unreachable)?;
            let _ = tcp.set_nodelay(true);
            let (mut r, write) = tcp.into_split();
            let reader = tokio::spawn(async move {
                let mut buf = vec![0u8; DATAGRAM];
                loop {
                    let Ok(len) = r.read_u16().await else { return };
                    let Some(packet) = buf.get_mut(..usize::from(len)) else { return };
                    if r.read_exact(packet).await.is_err() || tx.send(packet.to_vec()).await.is_err() {
                        return;
                    }
                }
            });
            return Ok(Self { write: Write::Tcp(write), read, reader });
        }
        let server = tokio::net::lookup_host(address)
            .await
            .map_err(|_| VpnError::Unreachable)?
            .next()
            .ok_or(VpnError::Unreachable)?;
        let any: std::net::SocketAddr = if server.is_ipv4() { ([0, 0, 0, 0], 0).into() } else { ([0u16; 8], 0).into() };
        let udp = Arc::new(UdpSocket::bind(any).await.map_err(|_| VpnError::Local)?);
        udp.connect(server).await.map_err(|_| VpnError::Unreachable)?;
        let socket = Arc::clone(&udp);
        let reader = tokio::spawn(async move {
            let mut buf = vec![0u8; DATAGRAM];
            loop {
                // A refused port reports here; the silence that follows is what ends the session.
                let Ok(got) = socket.recv(&mut buf).await else {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                };
                let Some(packet) = buf.get(..got) else { continue };
                if tx.send(packet.to_vec()).await.is_err() {
                    return;
                }
            }
        });
        Ok(Self { write: Write::Udp(udp), read, reader })
    }

    async fn send(&mut self, packet: &[u8]) -> Result<(), VpnError> {
        match &mut self.write {
            Write::Udp(udp) => {
                // A datagram that fails to leave is a lost packet, not a dead link.
                let _ = udp.send(packet).await;
                Ok(())
            }
            Write::Tcp(tcp) => {
                let len = u16::try_from(packet.len()).map_err(|_| VpnError::Protocol)?;
                let mut framed = Vec::with_capacity(packet.len().saturating_add(2));
                framed.extend_from_slice(&len.to_be_bytes());
                framed.extend_from_slice(packet);
                tcp.write_all(&framed).await.map_err(|_| VpnError::Lost)
            }
        }
    }
}

pub struct Session {
    link: Link,
    control: Control,
    data: Data,
    ping: Duration,
    dead_after: Duration,
    /// The same with a backup to go to: three of the server's own pings, if it said that it pings.
    silent: Duration,
    reneg: Duration,
}

fn is_data(packet: &[u8]) -> bool {
    packet.first().is_some_and(|b| matches!(b >> 3, OP_DATA_V1 | OP_DATA_V2))
}

async fn flush(link: &mut Link, control: &mut Control, now: Instant) -> Result<(), VpnError> {
    for packet in control.outgoing(now) {
        link.send(&packet).await?;
    }
    Ok(())
}

/// Up to the pushed options, on one server.
async fn handshake(config: &Arc<Config>, remote: &Remote) -> Result<(Session, Params), VpnError> {
    let mut link = Link::open(remote).await?;
    let started = Instant::now();
    let mut control = Control::new(Arc::clone(config), started)?;
    let mut heard = false;
    let mut asked: Option<Instant> = None;
    loop {
        let now = Instant::now();
        flush(&mut link, &mut control, now).await?;
        if asked.is_some_and(|at| now.saturating_duration_since(at) >= PUSH_RETRY) {
            control.request_push()?;
            asked = Some(now);
            flush(&mut link, &mut control, now).await?;
        }
        let elapsed = now.saturating_duration_since(started);
        if elapsed > CONNECT_LIMIT || (!heard && elapsed > FIRST_ANSWER) {
            return Err(VpnError::Unreachable);
        }
        match tokio::time::timeout(TICK, link.read.recv()).await {
            Ok(Some(packet)) => {
                if !is_data(&packet) {
                    heard = true;
                    control.input(&packet, Instant::now())?;
                }
            }
            Ok(None) => return Err(VpnError::Lost),
            Err(_) => {}
        }
        while let Some(event) = control.next_event() {
            match event {
                Event::Ready => {
                    control.request_push()?;
                    asked = Some(Instant::now());
                }
                Event::Pushed(text) => return finish(link, control, config, &text),
                Event::AuthFailed => return Err(VpnError::Auth),
                Event::Restart => return Err(VpnError::Lost),
                Event::Rekeyed(_) => {}
            }
        }
    }
}

fn finish(link: Link, mut control: Control, config: &Config, text: &str) -> Result<(Session, Params), VpnError> {
    let pushed = Pushed::parse(text);
    if pushed.addresses.is_empty() {
        return Err(VpnError::Protocol);
    }
    let cipher = pushed
        .cipher
        .or(config.fallback_cipher)
        .filter(|c| config.ciphers.contains(c) || config.fallback_cipher == Some(*c))
        .ok_or(VpnError::Protocol)?;
    let key = control.first_keys(pushed.ekm, cipher)?;
    control.set_token(pushed.token);
    let data = Data::new(key, pushed.peer_id, pushed.framing.unwrap_or(Framing::None));
    let dns = if !pushed.dns.is_empty() {
        pushed.dns
    } else if !config.dns.is_empty() {
        config.dns.clone()
    } else {
        FALLBACK_DNS.to_vec()
    };
    let params = Params { addresses: pushed.addresses, allowed: Vec::new(), dns, mtu: MTU };
    let ping = pushed.ping.unwrap_or(PING_EVERY);
    let dead_after = pushed.dead_after.unwrap_or(PING_DEAD);
    let silent = pushed.ping.map_or(dead_after, |p| p.saturating_mul(3).max(SILENT).min(dead_after));
    Ok((Session { link, control, data, ping, dead_after, silent, reneg: config.reneg }, params))
}

impl Session {
    pub async fn connect(config: &Arc<Config>) -> Result<(Self, Params), VpnError> {
        let mut last = VpnError::Unreachable;
        for remote in &config.remotes {
            match handshake(config, remote).await {
                Ok(done) => return Ok(done),
                // These hold for every server of a config.
                Err(e @ (VpnError::Auth | VpnError::Certificate | VpnError::Local)) => return Err(e),
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    pub async fn run(mut self, mut pipe: Pipe, backup: Backup) -> VpnError {
        match self.pump(&mut pipe, backup).await {
            Ok(never) => match never {},
            Err(e) => e,
        }
    }

    async fn pump(&mut self, pipe: &mut Pipe, backup: Backup) -> Result<std::convert::Infallible, VpnError> {
        let mut tick = tokio::time::interval(TICK);
        let mut heard = Instant::now();
        let mut sent = Instant::now();
        loop {
            tokio::select! {
                packet = self.link.read.recv() => {
                    let packet = packet.ok_or(VpnError::Lost)?;
                    heard = Instant::now();
                    if is_data(&packet) {
                        if let Some(plain) = self.data.open(&packet)
                            && plain != PING
                        {
                            // A full queue drops the packet, as a congested link would.
                            let _ = pipe.to_stack.try_send(plain);
                        }
                    } else {
                        self.control.input(&packet, heard)?;
                        self.events()?;
                    }
                }
                packet = pipe.from_stack.recv() => {
                    let packet = packet.ok_or(VpnError::Local)?;
                    let wire = self.data.seal(&packet).ok_or(VpnError::Lost)?;
                    self.link.send(&wire).await?;
                    sent = Instant::now();
                }
                _ = tick.tick() => {
                    let now = Instant::now();
                    let quiet = now.saturating_duration_since(heard);
                    if quiet > self.dead_after
                        || (quiet > self.silent && backup.exists())
                        || self.control.stuck(now, REKEY_LIMIT)
                    {
                        return Err(VpnError::Lost);
                    }
                    let aged = !self.reneg.is_zero()
                        && now.saturating_duration_since(self.control.current_started()) > self.reneg;
                    if aged || self.data.packets_sent() > PID_LIMIT / 2 {
                        self.control.rekey(now)?;
                    }
                    if now.saturating_duration_since(sent) >= self.ping {
                        let wire = self.data.seal(&PING).ok_or(VpnError::Lost)?;
                        self.link.send(&wire).await?;
                        sent = now;
                    }
                    flush(&mut self.link, &mut self.control, now).await?;
                }
            }
        }
    }

    fn events(&mut self) -> Result<(), VpnError> {
        while let Some(event) = self.control.next_event() {
            match event {
                Event::Rekeyed(id) => {
                    let key = self.control.finish_rekey(id)?;
                    self.data.rotate(key);
                }
                Event::AuthFailed => return Err(VpnError::Auth),
                Event::Restart => return Err(VpnError::Lost),
                Event::Ready | Event::Pushed(_) => {}
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_subnet_push() {
        let p = Pushed::parse(
            ",route-gateway 10.8.0.1,topology subnet,ping 15,ping-restart 90,ifconfig 10.8.0.2 255.255.255.0,\
             dhcp-option DNS 10.8.0.1,peer-id 3,cipher AES-256-GCM,key-derivation tls-ekm,auth-token tok",
        );
        assert_eq!(p.addresses, vec!["10.8.0.2/24".parse::<IpNet>().unwrap()]);
        assert_eq!(p.dns, vec!["10.8.0.1".parse::<IpAddr>().unwrap()]);
        assert_eq!(p.peer_id, Some(3));
        assert_eq!(p.cipher, Some(Cipher::Aes256Gcm));
        assert!(p.ekm);
        assert_eq!(p.ping, Some(Duration::from_secs(15)));
        assert_eq!(p.dead_after, Some(Duration::from_secs(90)));
        assert_eq!(p.token.as_deref(), Some("tok"));
    }

    #[test]
    fn reads_a_point_to_point_push_with_ipv6() {
        let p = Pushed::parse(
            ",ifconfig 10.8.0.6 10.8.0.5,ifconfig-ipv6 fd00::1000/64 fd00::1,dns server 0 address 10.8.0.1 fd00::1",
        );
        assert_eq!(p.addresses, vec!["10.8.0.6/32".parse::<IpNet>().unwrap(), "fd00::1000/64".parse().unwrap()]);
        assert_eq!(p.dns.len(), 2);
    }

    #[test]
    fn reads_new_style_flags_and_compression() {
        assert!(Pushed::parse(",protocol-flags cc-exit tls-ekm dyn-tls-crypt").ekm);
        assert!(!Pushed::parse(",protocol-flags cc-exit").ekm);
        assert_eq!(Pushed::parse(",comp-lzo no").framing, Some(Framing::Lzo));
        assert_eq!(Pushed::parse(",compress").framing, Some(Framing::Swap));
        assert_eq!(Pushed::parse(",compress stub-v2").framing, Some(Framing::V2));
    }

    #[test]
    fn nonsense_in_a_push_is_ignored() {
        let p = Pushed::parse(",ifconfig x y,ping many,peer-id -1,cipher ROT13,,  ,ifconfig 1.2.3.4 255.0.255.0");
        assert_eq!(p.addresses, vec!["1.2.3.4/32".parse::<IpNet>().unwrap()]);
        assert_eq!((p.ping, p.peer_id, p.cipher), (None, None, None));
    }
}
