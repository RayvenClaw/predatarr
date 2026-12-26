//! TCP/IP on top of a tunnel's packets: `smoltcp`, driven by one task, with connections that are
//! ordinary async streams. There is no TUN device, so nothing here touches the host's routes.

use std::collections::VecDeque;
use std::future::poll_fn;
use std::io;
use std::net::IpAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicU16, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Context, Poll};
use std::time::Duration;

use ipnet::IpNet;
use smoltcp::iface::{Config, Interface, SocketHandle, SocketSet};
use smoltcp::phy::{self, Device, DeviceCapabilities, Medium};
use smoltcp::socket::dns::{self, GetQueryResultError};
use smoltcp::socket::tcp;
use smoltcp::time::{Duration as SmolDuration, Instant as SmolInstant};
use smoltcp::wire::{DnsQueryType, HardwareAddress, IpAddress, IpCidr};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::{Notify, mpsc};

use super::Params;
use crate::arr::client::local_ip;

const RX_BUFFER: usize = 512 * 1024;
/// Commands and TLS records; what predatarr sends over a tunnel is small.
const TX_BUFFER: usize = 64 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const DNS_TIMEOUT: Duration = Duration::from_secs(5);
const DNS_SLOTS: usize = 16;
const KEEP_ALIVE: Duration = Duration::from_secs(30);
/// A connection that takes this long to open is reason enough to ask whether anything can.
const SLOW: Duration = Duration::from_secs(3);
/// No answer for this long ends a connection, even to its keep-alives.
const SILENCE: Duration = Duration::from_secs(120);
/// How long a closed connection may linger before it is cut.
const LINGER: Duration = Duration::from_secs(30);
/// Packets taken in one go, so a flood cannot keep the task from sending.
const BATCH: usize = 512;
const TX_QUEUE: usize = 512;
const FIRST_PORT: u16 = 49152;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum NetError {
    #[error("the name did not resolve through the tunnel")]
    Dns,
    #[error("the tunnel has no route there")]
    NoRoute,
    #[error("the connection was refused")]
    Refused,
    #[error("timed out")]
    Timeout,
}

/// The stack's link: packets are queued by the task, never by smoltcp.
#[derive(Default)]
struct Link {
    rx: VecDeque<Vec<u8>>,
    tx: Vec<Vec<u8>>,
    mtu: usize,
}

struct RxToken(Vec<u8>);
struct TxToken<'a>(&'a mut Vec<Vec<u8>>);

impl phy::RxToken for RxToken {
    fn consume<R, F: FnOnce(&[u8]) -> R>(self, f: F) -> R {
        f(&self.0)
    }
}

impl phy::TxToken for TxToken<'_> {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, len: usize, f: F) -> R {
        let mut packet = vec![0; len];
        let result = f(&mut packet);
        self.0.push(packet);
        result
    }
}

impl Device for Link {
    type RxToken<'a> = RxToken;
    type TxToken<'a> = TxToken<'a>;

    fn receive(&mut self, _: SmolInstant) -> Option<(RxToken, TxToken<'_>)> {
        if self.tx.len() >= TX_QUEUE {
            return None;
        }
        let packet = self.rx.pop_front()?;
        Some((RxToken(packet), TxToken(&mut self.tx)))
    }

    fn transmit(&mut self, _: SmolInstant) -> Option<TxToken<'_>> {
        (self.tx.len() < TX_QUEUE).then_some(TxToken(&mut self.tx))
    }

    fn capabilities(&self) -> DeviceCapabilities {
        let mut caps = DeviceCapabilities::default();
        caps.medium = Medium::Ip;
        caps.max_transmission_unit = self.mtu;
        caps
    }
}

struct Core {
    iface: Interface,
    link: Link,
    sockets: SocketSet<'static>,
    dns: SocketHandle,
    /// Connections their owner dropped, until they are closed or their time is up.
    closing: Vec<(SocketHandle, SmolInstant)>,
    dead: bool,
}

/// One tunnel's network: its address, its routes, its connections.
pub struct Net {
    core: Mutex<Core>,
    poke: Notify,
    started: tokio::time::Instant,
    allowed: Vec<IpNet>,
    has_v4: bool,
    has_v6: bool,
    next_port: AtomicU16,
    /// Connections something holds, without those of a check.
    open: AtomicUsize,
    /// When, since `started` in ms and never 0, an address on the internet last answered.
    heard: AtomicU64,
    /// A connection to the internet failed or is slow, and nothing has answered since it began.
    doubted: Notify,
}

fn smol_ip(ip: IpAddr) -> IpAddress {
    match ip {
        IpAddr::V4(v4) => IpAddress::Ipv4(v4),
        IpAddr::V6(v6) => IpAddress::Ipv6(v6),
    }
}

impl Net {
    pub fn new(params: &Params) -> Arc<Self> {
        let started = tokio::time::Instant::now();
        let mut link = Link { mtu: params.mtu, ..Link::default() };
        let mut config = Config::new(HardwareAddress::Ip);
        config.random_seed = u64::from_le_bytes(crate::secrets::random_bytes());
        let mut iface = Interface::new(config, &mut link, SmolInstant::from_millis(0));
        iface.update_ip_addrs(|addrs| {
            for net in &params.addresses {
                let _ = addrs.push(IpCidr::new(smol_ip(net.addr()), net.prefix_len()));
            }
        });
        // There is one link and no neighbours: the gateway's address is never looked at.
        for net in &params.addresses {
            let _ = match net.addr() {
                IpAddr::V4(v4) => iface.routes_mut().add_default_ipv4_route(v4).map(|_| ()),
                IpAddr::V6(v6) => iface.routes_mut().add_default_ipv6_route(v6).map(|_| ()),
            };
        }
        let mut sockets = SocketSet::new(Vec::new());
        let servers: Vec<IpAddress> = params.dns.iter().copied().map(smol_ip).take(4).collect();
        let slots: Vec<Option<dns::DnsQuery>> = (0..DNS_SLOTS).map(|_| None).collect();
        let dns = sockets.add(dns::Socket::new(&servers, slots));
        let first = u16::from_le_bytes(crate::secrets::random_bytes());
        Arc::new(Self {
            core: Mutex::new(Core { iface, link, sockets, dns, closing: Vec::new(), dead: false }),
            poke: Notify::new(),
            started,
            allowed: params.allowed.clone(),
            has_v4: params.addresses.iter().any(|n| n.addr().is_ipv4()),
            has_v6: params.addresses.iter().any(|n| n.addr().is_ipv6()),
            next_port: AtomicU16::new(first),
            open: AtomicUsize::new(0),
            heard: AtomicU64::new(0),
            doubted: Notify::new(),
        })
    }

    fn core(&self) -> MutexGuard<'_, Core> {
        self.core.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn now(&self) -> SmolInstant {
        SmolInstant::from_millis(i64::try_from(self.started.elapsed().as_millis()).unwrap_or(i64::MAX))
    }

    pub fn open_connections(&self) -> usize {
        self.open.load(Ordering::Relaxed)
    }

    /// Fail every connection. They error at once; nothing reaches them after this.
    pub fn kill(&self) {
        let mut core = self.core();
        core.dead = true;
        let dns = core.dns;
        let handles: Vec<SocketHandle> =
            core.sockets.iter().map(|(handle, _)| handle).filter(|handle| *handle != dns).collect();
        for handle in handles {
            core.sockets.get_mut::<tcp::Socket>(handle).abort();
        }
    }

    /// Move packets until the session ends.
    pub async fn run(self: Arc<Self>, mut packets: mpsc::Receiver<Vec<u8>>, out: mpsc::Sender<Vec<u8>>) {
        let mut delay = Duration::from_millis(100);
        loop {
            let mut taken: Vec<Vec<u8>> = Vec::new();
            tokio::select! {
                biased;
                packet = packets.recv() => match packet {
                    Some(packet) => taken.push(packet),
                    None => return,
                },
                () = self.poke.notified() => {}
                () = tokio::time::sleep(delay) => {}
            }
            while taken.len() < BATCH {
                match packets.try_recv() {
                    Ok(packet) => taken.push(packet),
                    Err(_) => break,
                }
            }
            let now = self.now();
            let sent = {
                let mut guard = self.core();
                let core = &mut *guard;
                core.link.rx.extend(taken);
                core.iface.poll(now, &mut core.link, &mut core.sockets);
                reap(core, now);
                delay = core
                    .iface
                    .poll_delay(now, &core.sockets)
                    .map_or(Duration::from_millis(250), |d| Duration::from_micros(d.total_micros()))
                    .min(Duration::from_millis(250));
                if !core.link.rx.is_empty() || !core.link.tx.is_empty() {
                    delay = Duration::ZERO;
                }
                std::mem::take(&mut core.link.tx)
            };
            for packet in sent {
                if out.send(packet).await.is_err() {
                    return;
                }
            }
        }
    }

    /// A connection to `host`, a name or an address, through the tunnel.
    pub async fn connect(self: &Arc<Self>, host: &str, port: u16) -> Result<TcpConn, NetError> {
        let ip = match host.parse::<IpAddr>() {
            Ok(ip) => ip,
            Err(_) => self.doubting(self.resolve(host)).await?,
        };
        if local_ip(ip) { self.open(ip, port, true).await } else { self.doubting(self.open(ip, port, true)).await }
    }

    /// Run `work`, which needs the internet, and raise a doubt while it waits or when it fails.
    async fn doubting<T>(&self, work: impl Future<Output = Result<T, NetError>>) -> Result<T, NetError> {
        let began = tokio::time::Instant::now();
        let doubt = || {
            if !self.heard_since(began) {
                self.doubted.notify_one();
            }
        };
        let mut work = std::pin::pin!(work);
        let done = match tokio::time::timeout(SLOW, &mut work).await {
            Ok(done) => done,
            Err(_) => {
                doubt();
                work.await
            }
        };
        if done.is_err() {
            doubt();
        }
        done
    }

    /// Wait for a reason to ask whether the internet is still there.
    pub(super) async fn doubted(&self) {
        self.doubted.notified().await;
    }

    /// Whether an address on the internet has answered since `then`: with a connection or with data
    /// on one. An answer to a DNS query says nothing, as a VPN's own server gives those.
    pub(super) fn heard_since(&self, then: tokio::time::Instant) -> bool {
        let heard = Duration::from_millis(self.heard.load(Ordering::Relaxed));
        !heard.is_zero() && self.started.checked_add(heard).is_some_and(|heard| heard >= then)
    }

    fn hear(&self) {
        // Rounded up, so that what was just heard counts as heard since a moment ago.
        let now = u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX).saturating_add(1);
        self.heard.store(now, Ordering::Relaxed);
    }

    /// A bare connection to `ip`, for a check. It does not count as a use of the tunnel.
    pub(super) async fn knock(self: &Arc<Self>, ip: IpAddr, port: u16) -> bool {
        self.open(ip, port, false).await.is_ok()
    }

    async fn open(self: &Arc<Self>, ip: IpAddr, port: u16, counted: bool) -> Result<TcpConn, NetError> {
        if !self.routes_to(ip) {
            return Err(NetError::NoRoute);
        }
        let handle = {
            let mut socket = tcp::Socket::new(
                tcp::SocketBuffer::new(vec![0; RX_BUFFER]),
                tcp::SocketBuffer::new(vec![0; TX_BUFFER]),
            );
            socket.set_nagle_enabled(false);
            socket.set_keep_alive(Some(SmolDuration::from_secs(KEEP_ALIVE.as_secs())));
            socket.set_timeout(Some(SmolDuration::from_secs(SILENCE.as_secs())));
            let local = self.next_port.fetch_add(1, Ordering::Relaxed) | FIRST_PORT;
            let mut guard = self.core();
            let core = &mut *guard;
            if core.dead {
                return Err(NetError::NoRoute);
            }
            socket.connect(core.iface.context(), (smol_ip(ip), port), local).map_err(|_| NetError::NoRoute)?;
            core.sockets.add(socket)
        };
        if counted {
            self.open.fetch_add(1, Ordering::Relaxed);
        }
        let conn = TcpConn { net: Arc::clone(self), handle, counted, outside: !local_ip(ip) };
        self.poke.notify_one();
        let established = poll_fn(|cx| {
            let mut core = self.core();
            let socket = core.sockets.get_mut::<tcp::Socket>(handle);
            match socket.state() {
                tcp::State::Established | tcp::State::CloseWait => Poll::Ready(Ok(())),
                tcp::State::Closed => Poll::Ready(Err(NetError::Refused)),
                _ => {
                    socket.register_send_waker(cx.waker());
                    Poll::Pending
                }
            }
        });
        match tokio::time::timeout(CONNECT_TIMEOUT, established).await {
            Ok(Ok(())) => {
                if conn.outside {
                    self.hear();
                }
                Ok(conn)
            }
            Ok(Err(e)) => Err(e),
            Err(_) => Err(NetError::Timeout),
        }
    }

    pub(super) fn routes_to(&self, ip: IpAddr) -> bool {
        let family = match ip {
            IpAddr::V4(_) => self.has_v4,
            IpAddr::V6(_) => self.has_v6,
        };
        family && (self.allowed.is_empty() || self.allowed.iter().any(|net| net.contains(&ip)))
    }

    /// Ask the tunnel's own servers: a lookup here must not tell the host's resolver the name.
    async fn resolve(&self, name: &str) -> Result<IpAddr, NetError> {
        let mut last = NetError::Dns;
        let families = [(self.has_v4, DnsQueryType::A), (self.has_v6, DnsQueryType::Aaaa)];
        for (_, kind) in families.into_iter().filter(|(usable, _)| *usable) {
            match self.query(name, kind).await {
                Ok(ip) => return Ok(ip),
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    async fn query(&self, name: &str, kind: DnsQueryType) -> Result<IpAddr, NetError> {
        let query = {
            let mut guard = self.core();
            let core = &mut *guard;
            if core.dead {
                return Err(NetError::NoRoute);
            }
            let socket = core.sockets.get_mut::<dns::Socket>(core.dns);
            socket.start_query(core.iface.context(), name, kind).map_err(|_| NetError::Dns)?
        };
        self.poke.notify_one();
        let answer = poll_fn(|cx| {
            let mut guard = self.core();
            let core = &mut *guard;
            let socket = core.sockets.get_mut::<dns::Socket>(core.dns);
            match socket.get_query_result(query) {
                Err(GetQueryResultError::Pending) => {
                    socket.register_query_waker(query, cx.waker());
                    Poll::Pending
                }
                Err(GetQueryResultError::Failed) => Poll::Ready(Err(NetError::Dns)),
                Ok(found) => Poll::Ready(found.first().map(|ip| IpAddr::from(*ip)).ok_or(NetError::Dns)),
            }
        });
        match tokio::time::timeout(DNS_TIMEOUT, answer).await {
            Ok(answer) => answer,
            Err(_) => {
                let mut guard = self.core();
                let core = &mut *guard;
                core.sockets.get_mut::<dns::Socket>(core.dns).cancel_query(query);
                Err(NetError::Timeout)
            }
        }
    }

    /// A socket that takes one connection on `port`, as a server inside the tunnel would.
    #[cfg(test)]
    pub(crate) fn listen(self: &Arc<Self>, port: u16) -> TcpConn {
        let mut socket =
            tcp::Socket::new(tcp::SocketBuffer::new(vec![0; RX_BUFFER]), tcp::SocketBuffer::new(vec![0; TX_BUFFER]));
        socket.listen(port).unwrap();
        let handle = self.core().sockets.add(socket);
        self.open.fetch_add(1, Ordering::Relaxed);
        TcpConn { net: Arc::clone(self), handle, counted: true, outside: false }
    }
}

/// Remove what has finished closing.
fn reap(core: &mut Core, now: SmolInstant) {
    let closing = std::mem::take(&mut core.closing);
    for (handle, deadline) in closing {
        let socket = core.sockets.get_mut::<tcp::Socket>(handle);
        if now >= deadline {
            socket.abort();
        }
        if socket.state() == tcp::State::Closed {
            core.sockets.remove(handle);
        } else {
            core.closing.push((handle, deadline));
        }
    }
}

fn opening(socket: &tcp::Socket<'_>) -> bool {
    matches!(socket.state(), tcp::State::Listen | tcp::State::SynSent | tcp::State::SynReceived)
}

/// A TCP connection inside a tunnel.
pub struct TcpConn {
    net: Arc<Net>,
    handle: SocketHandle,
    /// Something uses the tunnel for as long as it holds this.
    counted: bool,
    /// The far end is an address on the internet.
    outside: bool,
}

impl AsyncRead for TcpConn {
    fn poll_read(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        let mut core = this.net.core();
        let socket = core.sockets.get_mut::<tcp::Socket>(this.handle);
        if socket.can_recv() {
            let got = socket.recv_slice(buf.initialize_unfilled()).map_err(io::Error::other)?;
            buf.advance(got);
            drop(core);
            if this.outside {
                this.net.hear();
            }
            this.net.poke.notify_one();
            return Poll::Ready(Ok(()));
        }
        if socket.may_recv() || opening(socket) {
            socket.register_recv_waker(cx.waker());
            return Poll::Pending;
        }
        // Closed: a clean end reads as the end of the stream, anything else as the failure it is.
        match socket.state() {
            tcp::State::Closed if core.dead => Poll::Ready(Err(io::ErrorKind::ConnectionAborted.into())),
            _ => Poll::Ready(Ok(())),
        }
    }
}

impl AsyncWrite for TcpConn {
    fn poll_write(self: Pin<&mut Self>, cx: &mut Context<'_>, data: &[u8]) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        let mut core = this.net.core();
        let socket = core.sockets.get_mut::<tcp::Socket>(this.handle);
        if socket.can_send() {
            let sent = socket.send_slice(data).map_err(io::Error::other)?;
            drop(core);
            this.net.poke.notify_one();
            return Poll::Ready(Ok(sent));
        }
        if !socket.may_send() && !opening(socket) {
            return Poll::Ready(Err(io::ErrorKind::BrokenPipe.into()));
        }
        socket.register_send_waker(cx.waker());
        Poll::Pending
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        this.net.core().sockets.get_mut::<tcp::Socket>(this.handle).close();
        this.net.poke.notify_one();
        Poll::Ready(Ok(()))
    }
}

impl Drop for TcpConn {
    fn drop(&mut self) {
        let deadline = self.net.now() + SmolDuration::from_secs(LINGER.as_secs());
        let mut core = self.net.core();
        core.sockets.get_mut::<tcp::Socket>(self.handle).close();
        core.closing.push((self.handle, deadline));
        drop(core);
        if self.counted {
            self.net.open.fetch_sub(1, Ordering::Relaxed);
        }
        self.net.poke.notify_one();
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use super::*;

    fn params(address: &str, allowed: &[&str]) -> Params {
        Params {
            addresses: vec![address.parse().unwrap()],
            allowed: allowed.iter().map(|a| a.parse().unwrap()).collect(),
            dns: vec![],
            mtu: 1400,
        }
    }

    /// Two stacks on one wire.
    fn pair(allowed: &[&str]) -> (Arc<Net>, Arc<Net>) {
        let a = Net::new(&params("10.0.0.1/32", allowed));
        let b = Net::new(&params("10.0.0.2/32", &[]));
        let (a_tx, a_rx) = mpsc::channel(4096);
        let (b_tx, b_rx) = mpsc::channel(4096);
        tokio::spawn(Arc::clone(&a).run(b_rx, a_tx));
        tokio::spawn(Arc::clone(&b).run(a_rx, b_tx));
        (a, b)
    }

    #[tokio::test]
    async fn carries_a_stream_both_ways_and_ends_cleanly() {
        let (a, b) = pair(&[]);
        let mut server = b.listen(119);
        let payload: Vec<u8> = (0..2_000_000u32).map(|i| i as u8).collect();
        let sent = payload.clone();
        let far = tokio::spawn(async move {
            let mut hello = [0u8; 5];
            server.read_exact(&mut hello).await.unwrap();
            assert_eq!(&hello, b"hello");
            server.write_all(&sent).await.unwrap();
            server.shutdown().await.unwrap();
        });
        let mut conn = a.connect("10.0.0.2", 119).await.unwrap();
        assert_eq!(a.open_connections(), 1);
        conn.write_all(b"hello").await.unwrap();
        let mut got = Vec::new();
        conn.read_to_end(&mut got).await.unwrap();
        assert!(got == payload, "{} of {} bytes", got.len(), payload.len());
        far.await.unwrap();
    }

    #[tokio::test]
    async fn a_closed_port_is_refused() {
        let (a, _b) = pair(&[]);
        assert_eq!(a.connect("10.0.0.2", 9).await.err(), Some(NetError::Refused));
    }

    #[tokio::test]
    async fn only_routes_the_tunnel_has_are_taken() {
        let (a, _b) = pair(&["10.0.0.0/24"]);
        assert_eq!(a.connect("192.0.2.1", 80).await.err(), Some(NetError::NoRoute));
        assert_eq!(a.connect("2001:db8::1", 80).await.err(), Some(NetError::NoRoute), "no v6 address");
    }

    #[tokio::test]
    async fn killing_the_network_fails_open_connections() {
        let (a, b) = pair(&[]);
        let _server = b.listen(119);
        let mut conn = a.connect("10.0.0.2", 119).await.unwrap();
        a.kill();
        let mut buf = [0u8; 1];
        assert!(conn.read(&mut buf).await.is_err());
        assert!(conn.write_all(b"x").await.is_err());
        assert_eq!(a.connect("10.0.0.2", 119).await.err(), Some(NetError::NoRoute));
    }

    #[tokio::test]
    async fn a_name_needs_the_tunnels_resolver() {
        let (a, _b) = pair(&[]);
        assert!(a.connect("example.com", 80).await.is_err(), "no server was given");
    }
}
