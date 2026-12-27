//! WireGuard: a wg-quick `.conf`, and one peer reached over UDP. The Noise protocol is `boringtun`'s;
//! this is the socket around it and the config. Hooks such as `PostUp` are ignored: nothing runs.

use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use base64::Engine;
use boringtun::noise::errors::WireGuardError;
use boringtun::noise::{Tunn, TunnResult};
use boringtun::x25519::{PublicKey, StaticSecret};
use ipnet::IpNet;
use tokio::net::UdpSocket;
use tokio::time::Instant;
use zeroize::Zeroizing;

use super::{Backup, FALLBACK_DNS, Params, Pipe, SILENT, VpnError};
use crate::arr::validate_proxy_url;

/// wg-quick's default on an ethernet path.
const DEFAULT_MTU: usize = 1420;
const MTU_RANGE: std::ops::RangeInclusive<usize> = 576..=9000;
const HANDSHAKE_TRIES: u32 = 3;
const HANDSHAKE_WAIT: Duration = Duration::from_secs(5);
const TICK: Duration = Duration::from_millis(100);
/// Room for a datagram at the largest MTU, with WireGuard's own header and tag.
const BUFFER: usize = 65_536;

pub struct Config {
    private: Zeroizing<[u8; 32]>,
    peer: [u8; 32],
    preshared: Option<Zeroizing<[u8; 32]>>,
    host: String,
    port: u16,
    keepalive: Option<u16>,
    addresses: Vec<IpNet>,
    allowed: Vec<IpNet>,
    dns: Vec<IpAddr>,
    mtu: usize,
}

fn key(value: &str) -> Result<Zeroizing<[u8; 32]>, &'static str> {
    let decoded = Zeroizing::new(
        base64::engine::general_purpose::STANDARD.decode(value.trim()).map_err(|_| "A WireGuard key is not valid.")?,
    );
    let mut out = Zeroizing::new([0u8; 32]);
    if decoded.len() != out.len() {
        return Err("A WireGuard key is not valid.");
    }
    out.copy_from_slice(&decoded);
    Ok(out)
}

/// `host:port` or `[v6]:port`.
fn host_port(value: &str) -> Option<(String, u16)> {
    let (host, port) = value.trim().rsplit_once(':')?;
    let host = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')).unwrap_or(host);
    Some((host.to_ascii_lowercase(), port.parse().ok().filter(|p| *p != 0)?))
}

/// An address list; a bare address means that one address.
fn nets(value: &str) -> Result<Vec<IpNet>, &'static str> {
    value
        .split(',')
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(|v| v.parse::<IpNet>().or_else(|_| v.parse::<IpAddr>().map(IpNet::from)))
        .collect::<Result<_, _>>()
        .map_err(|_| "A WireGuard address is not valid.")
}

/// Whether a VPN server's address may be dialled: the rule for every proxy.
pub(super) fn usable_server(host: &str, port: u16) -> Result<(), &'static str> {
    let url = if host.contains(':') { format!("socks5://[{host}]:{port}") } else { format!("socks5://{host}:{port}") };
    validate_proxy_url(&url).map(|_| ())
}

#[derive(PartialEq)]
enum Section {
    None,
    Interface,
    Peer,
}

impl Config {
    pub fn parse(text: &str) -> Result<Self, &'static str> {
        let mut section = Section::None;
        let mut peers = 0;
        let (mut private, mut peer, mut preshared, mut endpoint) = (None, None, None, None);
        let (mut keepalive, mut mtu) = (None, DEFAULT_MTU);
        let (mut addresses, mut allowed, mut dns) = (Vec::new(), Vec::new(), Vec::new());
        for line in text.lines() {
            let line = line.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            if line.eq_ignore_ascii_case("[interface]") {
                section = Section::Interface;
                continue;
            }
            if line.eq_ignore_ascii_case("[peer]") {
                section = Section::Peer;
                peers += 1;
                continue;
            }
            let Some((name, value)) = line.split_once('=') else {
                return Err("That is not a WireGuard config.");
            };
            let (name, value) = (name.trim().to_ascii_lowercase(), value.trim());
            match (&section, name.as_str()) {
                (Section::Interface, "privatekey") => private = Some(key(value)?),
                (Section::Interface, "address") => addresses.extend(nets(value)?),
                (Section::Interface, "mtu") => {
                    mtu = value.parse().ok().filter(|m| MTU_RANGE.contains(m)).ok_or("The MTU is 576–9000.")?;
                }
                (Section::Interface, "dns") => {
                    // Names here are search domains, which only a host's resolver has any use for.
                    dns.extend(value.split(',').filter_map(|v| v.trim().parse::<IpAddr>().ok()));
                }
                (Section::Peer, "publickey") => peer = Some(*key(value)?),
                (Section::Peer, "presharedkey") => preshared = Some(key(value)?),
                (Section::Peer, "allowedips") => allowed.extend(nets(value)?),
                (Section::Peer, "endpoint") => {
                    endpoint = Some(host_port(value).ok_or("The Endpoint must be host:port.")?);
                }
                (Section::Peer, "persistentkeepalive") if !value.eq_ignore_ascii_case("off") => {
                    let seconds: u16 = value.parse().map_err(|_| "PersistentKeepalive is 0–65535 seconds.")?;
                    keepalive = (seconds != 0).then_some(seconds);
                }
                _ => {}
            }
        }
        if peers != 1 {
            return Err("A WireGuard config here has exactly one [Peer].");
        }
        let private = private.ok_or("The config has no PrivateKey.")?;
        let peer = peer.ok_or("The config has no PublicKey.")?;
        let (host, port) = endpoint.ok_or("The config has no Endpoint.")?;
        usable_server(&host, port)?;
        if addresses.is_empty() {
            return Err("The config has no Address.");
        }
        if allowed.is_empty() {
            return Err("The config has no AllowedIPs.");
        }
        if dns.is_empty() {
            dns.extend(FALLBACK_DNS);
        }
        Ok(Self { private, peer, preshared, host, port, keepalive, addresses, allowed, dns, mtu })
    }

    pub fn server(&self) -> (&str, u16) {
        (&self.host, self.port)
    }
}

pub struct Session {
    tunn: Box<Tunn>,
    udp: UdpSocket,
    allowed: Vec<IpNet>,
}

async fn send(udp: &UdpSocket, result: TunnResult<'_>) -> bool {
    match result {
        TunnResult::WriteToNetwork(datagram) => {
            let _ = udp.send(datagram).await;
            true
        }
        _ => false,
    }
}

impl Session {
    /// Complete a handshake, so a wrong key reads as a failed test and not as a dead connection.
    pub async fn connect(config: &Config) -> Result<(Self, Params), VpnError> {
        let server: SocketAddr = tokio::net::lookup_host((config.host.as_str(), config.port))
            .await
            .map_err(|_| VpnError::Unreachable)?
            .next()
            .ok_or(VpnError::Unreachable)?;
        let any: SocketAddr = if server.is_ipv4() { ([0, 0, 0, 0], 0).into() } else { ([0u16; 8], 0).into() };
        let udp = UdpSocket::bind(any).await.map_err(|_| VpnError::Local)?;
        udp.connect(server).await.map_err(|_| VpnError::Unreachable)?;
        let mut tunn = Box::new(Tunn::new(
            StaticSecret::from(*config.private),
            PublicKey::from(config.peer),
            config.preshared.as_ref().map(|k| **k),
            config.keepalive,
            u32::from_le_bytes(crate::secrets::random_bytes()) >> 8,
            None,
        ));
        let mut out = vec![0u8; BUFFER];
        let mut datagram = vec![0u8; BUFFER];
        for _ in 0..HANDSHAKE_TRIES {
            send(&udp, tunn.format_handshake_initiation(&mut out, true)).await;
            let Ok(Ok(got)) = tokio::time::timeout(HANDSHAKE_WAIT, udp.recv(&mut datagram)).await else {
                continue;
            };
            let Some(answer) = datagram.get(..got) else { continue };
            let mut result = tunn.decapsulate(Some(server.ip()), answer, &mut out);
            while send(&udp, result).await {
                result = tunn.decapsulate(None, &[], &mut out);
            }
            if tunn.stats().0.is_some() {
                let params = Params {
                    addresses: config.addresses.clone(),
                    allowed: config.allowed.clone(),
                    dns: config.dns.clone(),
                    mtu: config.mtu,
                };
                return Ok((Self { tunn, udp, allowed: config.allowed.clone() }, params));
            }
        }
        Err(VpnError::Unreachable)
    }

    pub async fn run(mut self, mut pipe: Pipe, backup: Backup) -> VpnError {
        let mut out = vec![0u8; BUFFER];
        let mut datagram = vec![0u8; BUFFER];
        let mut tick = tokio::time::interval(TICK);
        // Since when the peer owes an answer: it says something within 10 s of any data it gets, a
        // keepalive if nothing else. WireGuard itself gives up only after a minute and a half.
        let mut owed: Option<Instant> = None;
        loop {
            tokio::select! {
                got = self.udp.recv(&mut datagram) => {
                    let Ok(got) = got else { return VpnError::Lost };
                    let Some(data) = datagram.get(..got) else { continue };
                    let mut src = Some(data);
                    while let Some(data) = src.take() {
                        let result = self.tunn.decapsulate(None, data, &mut out);
                        if !matches!(result, TunnResult::Err(_)) {
                            owed = None;
                        }
                        match result {
                            TunnResult::WriteToNetwork(reply) => {
                                let _ = self.udp.send(reply).await;
                                src = Some(&[]);
                            }
                            TunnResult::WriteToTunnelV4(packet, from) => {
                                self.deliver(packet, IpAddr::V4(from), &pipe);
                            }
                            TunnResult::WriteToTunnelV6(packet, from) => {
                                self.deliver(packet, IpAddr::V6(from), &pipe);
                            }
                            TunnResult::Done | TunnResult::Err(_) => {}
                        }
                    }
                }
                packet = pipe.from_stack.recv() => {
                    let Some(packet) = packet else { return VpnError::Local };
                    send(&self.udp, self.tunn.encapsulate(&packet, &mut out)).await;
                    owed.get_or_insert_with(Instant::now);
                }
                _ = tick.tick() => {
                    if owed.is_some_and(|since| since.elapsed() >= SILENT) && backup.exists() {
                        return VpnError::Lost;
                    }
                    match self.tunn.update_timers(&mut out) {
                        TunnResult::Err(WireGuardError::ConnectionExpired) => return VpnError::Lost,
                        result => { send(&self.udp, result).await; }
                    }
                }
            }
        }
    }

    /// WireGuard's cryptokey routing: a peer speaks only for the addresses it is allowed.
    fn deliver(&self, packet: &[u8], from: IpAddr, pipe: &Pipe) {
        if self.allowed.iter().any(|net| net.contains(&from)) {
            let _ = pipe.to_stack.try_send(packet.to_vec());
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::sync::mpsc;

    use super::*;
    use crate::vpn::stack::Net;
    use crate::vpn::{QUEUE, Tunnel, VpnSecret};

    const STANDARD: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;

    fn keypair() -> (String, String) {
        let secret = StaticSecret::from(crate::secrets::random_bytes::<32>());
        let public = PublicKey::from(&secret);
        (STANDARD.encode(secret.to_bytes()), STANDARD.encode(public.as_bytes()))
    }

    fn conf(private: &str, peer: &str, endpoint: &str) -> String {
        format!(
            "[Interface]\nPrivateKey = {private}\nAddress = 10.9.0.2/32\nDNS = 10.9.0.1\nMTU = 1380\nPostUp = rm -rf /\n\
             [Peer]\nPublicKey = {peer}\nEndpoint = {endpoint}\nAllowedIPs = 10.9.0.0/24\nPersistentKeepalive = 25\n"
        )
    }

    #[test]
    fn reads_a_wg_quick_config() {
        let (private, _) = keypair();
        let (_, peer) = keypair();
        let c = Config::parse(&conf(&private, &peer, "VPN.Example:51820")).unwrap();
        assert_eq!(c.server(), ("vpn.example", 51820));
        assert_eq!((c.mtu, c.keepalive), (1380, Some(25)));
        assert_eq!(c.dns, vec!["10.9.0.1".parse::<IpAddr>().unwrap()]);
        assert_eq!(c.allowed, vec!["10.9.0.0/24".parse::<IpNet>().unwrap()]);
        let v6 = Config::parse(&conf(&private, &peer, "[2001:db8::1]:51820")).unwrap();
        assert_eq!(v6.server(), ("2001:db8::1", 51820));
    }

    #[test]
    fn refuses_what_cannot_work() {
        let (private, _) = keypair();
        let (_, peer) = keypair();
        let good = conf(&private, &peer, "vpn.example:51820");
        let cases = [
            good.replace(&private, "short"),
            good.replace(&peer, "c2hvcnQ="),
            good.replace("vpn.example:51820", "vpn.example"),
            good.replace("vpn.example:51820", "169.254.169.254:51820"),
            good.replace("Address = 10.9.0.2/32\n", ""),
            good.replace("AllowedIPs = 10.9.0.0/24\n", ""),
            good.replace("MTU = 1380", "MTU = 10"),
            format!("{good}[Peer]\nPublicKey = {peer}\n"),
            "nonsense".to_owned(),
        ];
        for bad in cases {
            assert!(Config::parse(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn with_no_dns_it_asks_public_resolvers_through_the_tunnel() {
        let (private, _) = keypair();
        let (_, peer) = keypair();
        let c = Config::parse(&conf(&private, &peer, "x.test:1").replace("DNS = 10.9.0.1\n", "")).unwrap();
        assert_eq!(c.dns, FALLBACK_DNS.to_vec());
    }

    /// A running [`server`]. Its socket outlives the session: a closed one would answer "refused",
    /// and a dead host says nothing at all.
    struct Peer {
        session: tokio::task::JoinHandle<()>,
        /// Off: the server still answers, and passes nothing on.
        internet: Arc<AtomicBool>,
        _socket: Arc<UdpSocket>,
    }

    /// A WireGuard peer on loopback with a network behind it: a real handshake, real encryption.
    async fn server(secret: &str, client: &str) -> (u16, Arc<Net>, Peer) {
        let udp = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let socket = Arc::clone(&udp);
        let port = udp.local_addr().unwrap().port();
        let net = Net::new(&Params {
            addresses: vec!["10.9.0.1/24".parse().unwrap(), "203.0.113.9/32".parse().unwrap()],
            allowed: vec![],
            dns: vec![],
            mtu: 1380,
        });
        let (to_net, from_peer) = mpsc::channel(QUEUE);
        let (to_peer, mut from_net) = mpsc::channel::<Vec<u8>>(QUEUE);
        tokio::spawn(Arc::clone(&net).run(from_peer, to_peer));
        let mut tunn = Tunn::new(
            StaticSecret::from(*key(secret).unwrap()),
            PublicKey::from(*key(client).unwrap()),
            None,
            None,
            7,
            None,
        );
        let internet = Arc::new(AtomicBool::new(true));
        let passes = Arc::clone(&internet);
        let session = tokio::spawn(async move {
            let mut tick = tokio::time::interval(TICK);
            let mut buf = vec![0u8; BUFFER];
            let mut out = vec![0u8; BUFFER];
            loop {
                tokio::select! {
                    got = udp.recv_from(&mut buf) => {
                        let (n, from) = got.unwrap();
                        udp.connect(from).await.unwrap();
                        let mut src: &[u8] = &buf[..n];
                        loop {
                            match tunn.decapsulate(None, src, &mut out) {
                                TunnResult::WriteToNetwork(reply) => {
                                    udp.send(reply).await.unwrap();
                                    src = &[];
                                }
                                TunnResult::WriteToTunnelV4(packet, _) => {
                                    if passes.load(Ordering::Relaxed) {
                                        let _ = to_net.send(packet.to_vec()).await;
                                    }
                                    break;
                                }
                                _ => break,
                            }
                        }
                    }
                    // Its keepalives: what tells a live server from a dead one.
                    _ = tick.tick() => {
                        if let TunnResult::WriteToNetwork(d) = tunn.update_timers(&mut out) {
                            let _ = udp.send(d).await;
                        }
                    }
                    packet = from_net.recv() => {
                        let Some(packet) = packet else { return };
                        if let TunnResult::WriteToNetwork(d) = tunn.encapsulate(&packet, &mut out) {
                            udp.send(d).await.unwrap();
                        }
                    }
                }
            }
        });
        (port, net, Peer { session, internet, _socket: socket })
    }

    fn start(private: &str, peer: &str, port: u16) -> Arc<Tunnel> {
        let config = conf(private, peer, &format!("127.0.0.1:{port}"));
        let secret = VpnSecret { kind: crate::proxy::Scheme::Wireguard, config, username: None, password: None };
        Tunnel::start(secret.parse().unwrap()).unwrap()
    }

    /// The whole path: the socks5h endpoint a client gets, TCP inside, Noise, UDP.
    #[tokio::test]
    async fn a_connection_crosses_the_tunnel_from_the_proxy_door() {
        let (client_private, client_public) = keypair();
        let (server_private, server_public) = keypair();
        let (port, net, _session) = server(&server_private, &client_public).await;
        let mut far = net.listen(563);
        tokio::spawn(async move {
            let mut got = [0u8; 4];
            far.read_exact(&mut got).await.unwrap();
            assert_eq!(&got, b"ping");
            far.write_all(b"pong").await.unwrap();
            far.flush().await.unwrap();
            tokio::time::sleep(Duration::from_secs(1)).await;
        });
        let tunnel = start(&client_private, &server_public, port);
        tunnel.wait_up().await.unwrap();
        let mut stream = crate::proxy::dial(Some(tunnel.endpoint()), "10.9.0.1", 563).await.unwrap();
        stream.write_all(b"ping").await.unwrap();
        let mut answer = [0u8; 4];
        stream.read_exact(&mut answer).await.unwrap();
        assert_eq!(&answer, b"pong");
    }

    #[tokio::test]
    async fn a_wrong_login_for_the_door_is_refused() {
        let (client_private, _) = keypair();
        let (_, server_public) = keypair();
        let tunnel = start(&client_private, &server_public, 9);
        let port = tunnel.endpoint().port;
        let wrong = crate::proxy::Endpoint::new(crate::proxy::Scheme::Socks5h, "127.0.0.1", port, Some("a"), Some("b"));
        let got = crate::proxy::dial(Some(&wrong.unwrap()), "10.9.0.1", 563).await;
        assert_eq!(got.err(), Some(crate::proxy::DialError::ProxyAuth));
    }

    async fn echo(tunnel: &Tunnel) -> Option<String> {
        echo_from(tunnel, "10.9.0.1").await
    }

    async fn echo_from(tunnel: &Tunnel, host: &str) -> Option<String> {
        let mut stream = crate::proxy::dial(Some(tunnel.endpoint()), host, 563).await.ok()?;
        let mut name = String::new();
        stream.read_to_string(&mut name).await.ok()?;
        Some(name)
    }

    /// Every connection to port 563 is told `name`, so a client knows which server it reached.
    fn answers(net: Arc<Net>, name: &'static str) {
        for _ in 0..4 {
            let mut far = net.listen(563);
            tokio::spawn(async move {
                far.write_all(name.as_bytes()).await.unwrap();
                far.shutdown().await.unwrap();
                tokio::time::sleep(Duration::from_secs(5)).await;
            });
        }
    }

    /// Two real servers; the first stops answering mid-session, as a dead host does: no word of it.
    /// Slow by nature: silence is only known to be silence after `SILENT`.
    #[tokio::test]
    async fn a_server_that_goes_silent_is_replaced_by_the_backup_at_the_same_door() {
        let (client_private, client_public) = keypair();
        let (first_private, first_public) = keypair();
        let (second_private, second_public) = keypair();
        let (first_port, first_net, first) = server(&first_private, &client_public).await;
        let (second_port, second_net, _second) = server(&second_private, &client_public).await;
        answers(first_net, "first");
        answers(second_net, "second");
        let secret = |peer: &str, port| VpnSecret {
            kind: crate::proxy::Scheme::Wireguard,
            config: conf(&client_private, peer, &format!("127.0.0.1:{port}")),
            username: None,
            password: None,
        };
        crate::vpn::set_backup(b"silent-main", Some((b"silent-spare", secret(&second_public, second_port))));
        let tunnel = crate::vpn::saved(b"silent-main", &secret(&first_public, first_port)).unwrap();
        assert_eq!(echo(&tunnel).await.as_deref(), Some("first"));

        first.session.abort();
        let died = Instant::now();
        let took_over = loop {
            if let Some(name) = echo(&tunnel).await {
                break name;
            }
            assert!(died.elapsed() < SILENT * 2, "the backup never took over");
        };
        assert_eq!(took_over, "second");
        assert!(died.elapsed() > SILENT / 2, "that was a refusal, not silence");
        assert!(tunnel.on_backup());
    }

    /// The first server lives on and answers, but nothing is behind it any more. Its session stays up.
    /// Slow by nature: a short gap must not count.
    #[tokio::test]
    async fn a_server_without_internet_is_replaced_by_the_backup_and_stays_connected() {
        let (client_private, client_public) = keypair();
        let (first_private, first_public) = keypair();
        let (second_private, second_public) = keypair();
        let (first_port, first_net, first) = server(&first_private, &client_public).await;
        let (second_port, second_net, _second) = server(&second_private, &client_public).await;
        answers(first_net, "first");
        answers(second_net, "second");
        let secret = |peer: &str, port| VpnSecret {
            kind: crate::proxy::Scheme::Wireguard,
            config: conf(&client_private, peer, &format!("127.0.0.1:{port}")).replace("10.9.0.0/24", "0.0.0.0/0"),
            username: None,
            password: None,
        };
        crate::vpn::set_backup(b"empty-main", Some((b"empty-spare", secret(&second_public, second_port))));
        let tunnel = crate::vpn::saved(b"empty-main", &secret(&first_public, first_port)).unwrap();
        assert_eq!(echo_from(&tunnel, "203.0.113.9").await.as_deref(), Some("first"));

        first.internet.store(false, Ordering::Relaxed);
        let began = Instant::now();
        let took_over = loop {
            if let Some(name) = echo_from(&tunnel, "203.0.113.9").await {
                break name;
            }
            assert!(began.elapsed() < Duration::from_secs(45), "the backup never took over");
        };
        assert_eq!(took_over, "second");
        assert!(tunnel.on_backup());
        tokio::time::sleep(SILENT).await;
        assert!(tunnel.wait_up().await.is_ok(), "its server answers, so its session goes on");
        assert!(tunnel.on_backup());
    }

    /// A first server that was dead from the start: the backup answers within one dial.
    #[tokio::test]
    async fn a_first_connection_does_not_wait_for_a_dead_server() {
        let (client_private, client_public) = keypair();
        let (spare_private, spare_public) = keypair();
        let (port, net, _session) = server(&spare_private, &client_public).await;
        answers(net, "spare");
        let nobody = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let secret = |port| VpnSecret {
            kind: crate::proxy::Scheme::Wireguard,
            config: conf(&client_private, &spare_public, &format!("127.0.0.1:{port}")),
            username: None,
            password: None,
        };
        crate::vpn::set_backup(b"dead-main", Some((b"dead-spare", secret(port))));
        let tunnel = crate::vpn::saved(b"dead-main", &secret(nobody.local_addr().unwrap().port())).unwrap();
        assert_eq!(echo(&tunnel).await.as_deref(), Some("spare"));
        assert!(tunnel.on_backup(), "even before the first try has failed");
    }
}
