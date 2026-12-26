//! WireGuard and OpenVPN as outbound proxies (SPEC §7.11).
//!
//! Both run entirely in this process, in user space: the image has no TUN device, no capabilities
//! and no VPN binary, and it needs none. A session carries IP packets; [`stack`] is the TCP/IP stack
//! on top of it; [`socks`] is a SOCKS5 port on loopback, the one way into a tunnel. A saved VPN opens
//! as an ordinary `socks5h` [`Endpoint`] on that port, so the indexer client and the NNTP tunnels
//! need no VPN code, and nothing can miss it.
//!
//! Fail closed. The only sockets here are the one to the VPN server and the loopback port: a tunnel
//! that is down has no route anywhere else. DNS inside a tunnel goes to the tunnel's own servers,
//! never to the host's.
//!
//! A saved VPN may name another as its backup. The door is where that happens: while the first does
//! not answer, or answers with no internet behind it ([`reach`]), a new connection at its port goes
//! into the backup's tunnel, so what uses the VPN sees no change. A backup's own backup is not followed, and with both down nothing gets out.

pub mod openvpn;
mod reach;
pub mod socks;
pub mod stack;
pub mod wireguard;

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use ipnet::IpNet;
use serde::{Deserialize, Serialize};
use tokio::sync::{Notify, mpsc, watch};
use tokio::task::AbortHandle;
use tokio::time::Instant;
use zeroize::{Zeroize, Zeroizing};

use self::reach::Reach;
use self::stack::{Net, NetError, TcpConn};
use crate::proxy::{Endpoint, Scheme};
use crate::secrets::{SecretKey, SecretString, random_token, sha256};

/// The longest config a form may carry; the biggest real ones, with a full CA chain, are ~10 KiB.
pub const CONFIG_MAX: usize = 64 * 1024;
/// Resolvers for a config that names none. They are asked through the tunnel, so the host's stay out.
const FALLBACK_DNS: [IpAddr; 2] =
    [IpAddr::V4(std::net::Ipv4Addr::new(1, 1, 1, 1)), IpAddr::V4(std::net::Ipv4Addr::new(9, 9, 9, 9))];
/// How long a connection waits for a tunnel that is coming up.
const UP_TIMEOUT: Duration = Duration::from_secs(25);
/// A tunnel nothing used for this long closes; the next connection opens it again.
const IDLE: Duration = Duration::from_secs(10 * 60);
/// Waits between attempts while something still wants the tunnel.
const RETRY_MIN: Duration = Duration::from_secs(5);
const RETRY_MAX: Duration = Duration::from_secs(60);
/// How long a first try may take before a VPN's backup is asked too: longer than a handshake needs,
/// and short enough that the backup still comes up within a caller's own timeout.
const HEAD_START: Duration = Duration::from_secs(4);
/// A VPN that came back takes over from a working backup only after this long, so one that keeps
/// dropping does not take every new connection with it.
const SETTLE: Duration = Duration::from_secs(30);
/// With a backup, a server that owes an answer for this long is gone. Long enough for WireGuard's
/// keepalive (10 s) and two new handshakes (15 s, 20 s) to be tried first.
pub(crate) const SILENT: Duration = Duration::from_secs(25);
/// Packets queued between a session and the stack; past it, they are lost, as on any network.
pub(crate) const QUEUE: usize = 1024;

/// What a tunnel failed on. Words for logs and the API alike: they name no server, key or user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum VpnError {
    #[error("the VPN server did not answer")]
    Unreachable,
    #[error("the VPN server refused the login")]
    Auth,
    #[error("the VPN server's certificate is not the one the config trusts")]
    Certificate,
    #[error("the VPN server speaks something else, or wants what predatarr does not support")]
    Protocol,
    #[error("the VPN connection was lost")]
    Lost,
    #[error("the tunnel could not start")]
    Local,
}

impl VpnError {
    /// Stable code for the API.
    pub fn code(self) -> &'static str {
        match self {
            Self::Unreachable => "vpn_unreachable",
            Self::Auth => "vpn_auth_failed",
            Self::Certificate => "vpn_certificate",
            Self::Protocol => "vpn_protocol",
            Self::Lost => "vpn_lost",
            Self::Local => "internal",
        }
    }

    /// Words for the Test button.
    pub fn message(self) -> &'static str {
        match self {
            Self::Unreachable => "The VPN server did not answer. Check the address, the keys and the firewall.",
            Self::Auth => "The VPN server refused the user, password or certificate.",
            Self::Certificate => "The VPN server's certificate does not match the config.",
            Self::Protocol => "The VPN server wants something predatarr does not support.",
            Self::Lost => "The VPN connected, then dropped.",
            Self::Local => "The test could not start.",
        }
    }
}

/// The saved form of a VPN: its config as pasted, and the login OpenVPN asks for. Sealed whole in
/// `proxy_server.url_enc`.
#[derive(Serialize, Deserialize)]
pub struct VpnSecret {
    pub kind: Scheme,
    pub config: String,
    pub username: Option<String>,
    pub password: Option<String>,
}

impl Drop for VpnSecret {
    fn drop(&mut self) {
        self.config.zeroize();
        self.username.zeroize();
        self.password.zeroize();
    }
}

impl VpnSecret {
    pub fn to_json(&self) -> Zeroizing<Vec<u8>> {
        Zeroizing::new(serde_json::to_vec(self).unwrap_or_default())
    }

    /// `None` for anything else, such as the URL of a plain proxy.
    pub fn from_json(plain: &[u8]) -> Option<Self> {
        if plain.first() != Some(&b'{') {
            return None;
        }
        serde_json::from_slice(plain).ok()
    }

    /// Read the config; this is the trust boundary, so every field of it is checked here. Nothing
    /// in one is ever run or opened: hooks and file paths are ignored or refused.
    pub fn parse(&self) -> Result<Config, &'static str> {
        if self.config.len() > CONFIG_MAX {
            return Err("The config is over 64 KiB.");
        }
        match self.kind {
            Scheme::Wireguard => wireguard::Config::parse(&self.config).map(Config::Wireguard),
            Scheme::Openvpn => openvpn::Config::parse(&self.config, self.username.as_deref(), self.password.as_deref())
                .map(|c| Config::Openvpn(Arc::new(c))),
            _ => Err("This proxy type has no config."),
        }
    }
}

pub enum Config {
    Wireguard(wireguard::Config),
    Openvpn(Arc<openvpn::Config>),
}

impl Config {
    /// The server, as the list shows it. The first of them for an OpenVPN config with several.
    pub fn server(&self) -> (&str, u16) {
        match self {
            Self::Wireguard(c) => c.server(),
            Self::Openvpn(c) => c.server(),
        }
    }

    /// Whether a login typed for `self` may go where `other` connects.
    pub fn same_party(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Openvpn(a), Self::Openvpn(b)) => a.same_party(b),
            _ => false,
        }
    }
}

/// What the IP layer of a tunnel needs from its session.
pub struct Params {
    pub addresses: Vec<IpNet>,
    /// Where the tunnel may reach (WireGuard's AllowedIPs); empty means everywhere.
    pub allowed: Vec<IpNet>,
    pub dns: Vec<IpAddr>,
    pub mtu: usize,
}

/// Both ends a session pumps: packets for the stack, and packets from it.
pub struct Pipe {
    pub to_stack: mpsc::Sender<Vec<u8>>,
    pub from_stack: mpsc::Receiver<Vec<u8>>,
}

enum Session {
    Wireguard(wireguard::Session),
    Openvpn(Box<openvpn::Session>),
}

impl Session {
    async fn open(config: &Config) -> Result<(Self, Params), VpnError> {
        match config {
            Config::Wireguard(c) => wireguard::Session::connect(c).await.map(|(s, p)| (Self::Wireguard(s), p)),
            Config::Openvpn(c) => openvpn::Session::connect(c).await.map(|(s, p)| (Self::Openvpn(Box::new(s)), p)),
        }
    }

    async fn run(self, pipe: Pipe, backup: Backup) -> VpnError {
        match self {
            Self::Wireguard(s) => s.run(pipe, backup).await,
            Self::Openvpn(s) => s.run(pipe, backup).await,
        }
    }
}

#[derive(Clone)]
enum Status {
    Idle,
    /// `again`: the try before this one failed, or the session was lost.
    Connecting {
        again: bool,
    },
    Up {
        net: Arc<Net>,
        /// From when it is preferred to a backup that works. `None`: no internet is behind it.
        settled: Option<Instant>,
    },
    Failed(VpnError),
}

impl Status {
    /// Up, and with the internet behind it as far as is known.
    fn works(&self) -> bool {
        matches!(self, Self::Up { settled: Some(_), .. })
    }

    /// The network new connections prefer to a backup's.
    fn preferred(&self) -> Option<&Arc<Net>> {
        match self {
            Self::Up { net, settled: Some(at) } if Instant::now() >= *at => Some(net),
            _ => None,
        }
    }
}

/// What a tunnel is sealed as, and so what names it in [`TUNNELS`].
type Id = [u8; 32];

/// The backup of a saved VPN, looked up each time: it can be chosen or dropped while a tunnel runs.
#[derive(Clone, Copy)]
pub struct Backup(Option<Id>);

impl Backup {
    /// For a VPN that is not saved, or that is to be used alone.
    pub const NONE: Self = Self(None);

    pub fn exists(self) -> bool {
        self.0.is_some_and(|id| registry().backups.contains_key(&id))
    }

    /// Whether a switch depends on this VPN: it has a backup, or is one.
    fn matters(self) -> bool {
        self.0.is_some_and(|id| {
            let registry = registry();
            registry.backups.iter().any(|(main, (backup, _))| *main == id || *backup == id)
        })
    }

    /// Its tunnel, started if it was not.
    fn tunnel(self) -> Option<Arc<Tunnel>> {
        let mut registry = registry();
        let (id, secret) = registry.backups.get(&self.0?)?;
        let (id, secret) = (*id, Arc::clone(secret));
        registry.tunnel(id, &secret)
    }
}

/// One VPN: its loopback port, and a session that comes up when something wants it and closes when
/// nothing has for a while. The port stays the same, so clients built on it stay valid.
pub struct Tunnel {
    endpoint: Endpoint,
    gate: Gate,
    tasks: [AbortHandle; 2],
}

/// A way into a tunnel that leads nowhere else, its backup included. It closes when dropped.
pub struct Alone {
    endpoint: Endpoint,
    task: AbortHandle,
}

impl Alone {
    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }
}

impl Drop for Alone {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[derive(Default)]
struct Used {
    last: AtomicU64,
    wanted: Notify,
    /// The last connection went through the backup.
    detour: AtomicBool,
}

impl Used {
    fn touch(&self) {
        self.last.store(crate::now().unsigned_abs(), Ordering::Relaxed);
        self.wanted.notify_one();
    }

    fn idle_for(&self) -> Duration {
        Duration::from_secs(crate::now().unsigned_abs().saturating_sub(self.last.load(Ordering::Relaxed)))
    }
}

impl Tunnel {
    /// Bind the port and start waiting for the first connection. Needs the runtime.
    pub fn start(config: Config) -> Result<Arc<Self>, VpnError> {
        Self::start_with(config, Backup::NONE)
    }

    fn start_with(config: Config, backup: Backup) -> Result<Arc<Self>, VpnError> {
        let (tx, status) = watch::channel(Status::Idle);
        let gate = Gate { status, used: Arc::default(), backup };
        let (endpoint, serve) = door(gate.clone())?;
        let supervise = tokio::spawn(supervise(config, tx, Arc::clone(&gate.used), backup));
        Ok(Arc::new(Self { endpoint, gate, tasks: [supervise.abort_handle(), serve] }))
    }

    /// The `socks5h` proxy this tunnel is to everything that uses it.
    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }

    /// Another door into this tunnel, for a test of it and not of its backup.
    pub fn alone(&self) -> Result<Alone, VpnError> {
        let (endpoint, task) = door(Gate { backup: Backup::NONE, ..self.gate.clone() })?;
        Ok(Alone { endpoint, task })
    }

    /// Wait for the tunnel itself to come up: nothing, or why it did not.
    pub async fn wait_up(&self) -> Result<(), VpnError> {
        self.gate.net().await.map(|_| ())
    }

    /// Whether what goes through this VPN takes its backup now.
    pub fn on_backup(&self) -> bool {
        let away = match &*self.gate.status.borrow() {
            Status::Idle => false,
            Status::Connecting { .. } | Status::Failed(_) => true,
            up @ Status::Up { .. } => up.preferred().is_none(),
        };
        away && self.gate.used.detour.load(Ordering::Relaxed) && self.gate.backup.exists()
    }
}

/// A SOCKS port on loopback that leads through `gate`.
fn door(gate: Gate) -> Result<(Endpoint, AbortHandle), VpnError> {
    let bound = std::net::TcpListener::bind(("127.0.0.1", 0)).map_err(|_| VpnError::Local)?;
    bound.set_nonblocking(true).map_err(|_| VpnError::Local)?;
    let port = bound.local_addr().map_err(|_| VpnError::Local)?.port();
    let listener = tokio::net::TcpListener::from_std(bound).map_err(|_| VpnError::Local)?;

    // A local program that finds the port still needs these to use the tunnel.
    let user = SecretString::from(random_token());
    let pass = SecretString::from(random_token());
    let endpoint =
        Endpoint::new(Scheme::Socks5h, "127.0.0.1", port, Some(user.expose_secret()), Some(pass.expose_secret()))
            .map_err(|_| VpnError::Local)?;
    let serve = tokio::spawn(socks::serve(listener, user, pass, gate));
    Ok((endpoint, serve.abort_handle()))
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
    }
}

/// The way from the SOCKS port to whatever session is up.
#[derive(Clone)]
pub struct Gate {
    status: watch::Receiver<Status>,
    used: Arc<Used>,
    backup: Backup,
}

impl Gate {
    /// The network a new connection goes into: this VPN's, or its backup's while this one does not
    /// answer or has no internet. This one is wanted either way, so it is tried again all the while.
    async fn route(&self) -> Result<Arc<Net>, VpnError> {
        let Some(backup) = self.backup.tunnel() else { return self.net().await };
        self.used.touch();
        let seen = self.status.borrow().clone();
        match seen {
            Status::Up { net, settled: Some(at) } if Instant::now() >= at || !backup.gate.works() => {
                return Ok(self.took(net, false));
            }
            Status::Idle | Status::Connecting { again: false } => {
                let mut status = self.status.clone();
                let answered = status.wait_for(|s| matches!(s, Status::Up { .. } | Status::Failed(_)));
                if let Ok(Ok(seen)) = tokio::time::timeout(HEAD_START, answered).await
                    && let Status::Up { net, settled: Some(_) } = &*seen
                {
                    return Ok(self.took(Arc::clone(net), false));
                }
            }
            _ => {}
        }
        // One that has yet to settle is not waited for; it still serves if the backup fails.
        let mut status = self.status.clone();
        let returned = async { status.wait_for(|s| s.preferred().is_some()).await.ok()?.preferred().map(Arc::clone) };
        tokio::select! {
            Some(net) = returned => return Ok(self.took(net, false)),
            // With no internet behind either, there is nothing to gain by leaving this one.
            other = backup.gate.net() => if let Ok(net) = other
                && (backup.gate.works() || !self.is_up())
            {
                return Ok(self.took(net, true));
            }
        }
        self.net().await.map(|net| self.took(net, false))
    }

    /// Remember which way a connection went, and log a change.
    fn took(&self, net: Arc<Net>, detour: bool) -> Arc<Net> {
        if self.used.detour.swap(detour, Ordering::Relaxed) != detour {
            if detour {
                tracing::warn!("a VPN does not answer or has no internet: its backup takes over");
            } else {
                tracing::info!("new connections go through a VPN again, not through its backup");
            }
        }
        net
    }

    fn works(&self) -> bool {
        self.status.borrow().works()
    }

    fn is_up(&self) -> bool {
        matches!(*self.status.borrow(), Status::Up { .. })
    }

    /// This VPN's own network, once it is up.
    async fn net(&self) -> Result<Arc<Net>, VpnError> {
        self.used.touch();
        let mut status = self.status.clone();
        if matches!(*status.borrow(), Status::Failed(_)) {
            // A try is due; a caller should see that one, not the last one's result.
            let _ = tokio::time::timeout(Duration::from_millis(200), status.changed()).await;
        }
        let wait = status.wait_for(|s| matches!(s, Status::Up { .. } | Status::Failed(_)));
        let seen = tokio::time::timeout(UP_TIMEOUT, wait).await.map_err(|_| VpnError::Unreachable)?;
        match &*seen.map_err(|_| VpnError::Local)? {
            Status::Up { net, .. } => Ok(Arc::clone(net)),
            Status::Failed(e) => Err(*e),
            Status::Idle | Status::Connecting { .. } => Err(VpnError::Local),
        }
    }

    pub async fn connect(&self, host: &str, port: u16) -> Result<TcpConn, ConnectFailed> {
        let net = self.route().await.map_err(ConnectFailed::Tunnel)?;
        net.connect(host, port).await.map_err(ConnectFailed::Net)
    }
}

pub enum ConnectFailed {
    Tunnel(VpnError),
    Net(NetError),
}

async fn supervise(config: Config, status: watch::Sender<Status>, used: Arc<Used>, backup: Backup) {
    let mut wait = RETRY_MIN;
    let mut again = false;
    // Outlives a session: a VPN with no internet that closed or dropped has to show it is back.
    let mut reach = Reach::default();
    loop {
        if used.idle_for() >= IDLE || used.last.load(Ordering::Relaxed) == 0 {
            status.send_replace(Status::Idle);
            used.wanted.notified().await;
            again = false;
        }
        status.send_replace(Status::Connecting { again });
        let (session, params) = match Session::open(&config).await {
            Ok(opened) => opened,
            Err(e) => {
                tracing::warn!(error = %e, "a VPN did not connect");
                status.send_replace(Status::Failed(e));
                again = true;
                tokio::time::sleep(wait).await;
                wait = wait.saturating_mul(2).min(RETRY_MAX);
                continue;
            }
        };
        wait = RETRY_MIN;
        tracing::info!("a VPN connected");
        let settled = if again { Instant::now().checked_add(SETTLE) } else { None }.unwrap_or_else(Instant::now);
        let settled = (!reach.is_lost()).then_some(settled);

        let (to_stack, from_session) = mpsc::channel(QUEUE);
        let (to_session, from_stack) = mpsc::channel(QUEUE);
        let net = Net::new(&params);
        status.send_replace(Status::Up { net: Arc::clone(&net), settled });
        let ended = tokio::select! {
            e = session.run(Pipe { to_stack, from_stack }, backup) => Some(e),
            () = Arc::clone(&net).run(from_session, to_session) => Some(VpnError::Local),
            () = closes_when_idle(&net, &used) => None,
            never = reach.watch(&net, &status, backup) => match never {},
        };
        // Every open connection fails here; nothing can carry on outside the tunnel.
        net.kill();
        match ended {
            Some(e) => {
                tracing::warn!(error = %e, "a VPN went down");
                status.send_replace(Status::Failed(e));
                again = true;
                tokio::time::sleep(RETRY_MIN).await;
            }
            None => {
                tracing::info!("a VPN closed: nothing used it");
                again = false;
            }
        }
    }
}

async fn closes_when_idle(net: &Net, used: &Used) {
    loop {
        tokio::time::sleep(Duration::from_secs(30)).await;
        if net.open_connections() > 0 {
            used.touch();
        } else if used.idle_for() >= IDLE {
            return;
        }
    }
}

/// Running tunnels by what is sealed, so a changed config can never reach one started from the old,
/// and the backup of each saved VPN that has one.
#[derive(Default)]
struct Registry {
    running: HashMap<Id, Arc<Tunnel>>,
    backups: HashMap<Id, (Id, Arc<VpnSecret>)>,
}

impl Registry {
    fn tunnel(&mut self, id: Id, secret: &VpnSecret) -> Option<Arc<Tunnel>> {
        if let Some(tunnel) = self.running.get(&id) {
            return Some(Arc::clone(tunnel));
        }
        let config =
            secret.parse().map_err(|e| tracing::error!(error = e, "a saved VPN config cannot be used")).ok()?;
        let tunnel = Tunnel::start_with(config, Backup(Some(id))).ok()?;
        self.running.insert(id, Arc::clone(&tunnel));
        Some(tunnel)
    }
}

static TUNNELS: LazyLock<Mutex<Registry>> = LazyLock::new(Mutex::default);

fn registry() -> std::sync::MutexGuard<'static, Registry> {
    TUNNELS.lock().unwrap_or_else(|e| e.into_inner())
}

/// The tunnel of a saved VPN. `None`: its config cannot be used, and neither can what names it.
pub fn saved(sealed: &[u8], secret: &VpnSecret) -> Option<Arc<Tunnel>> {
    registry().tunnel(sha256(sealed), secret)
}

/// Whether the traffic of a saved VPN takes its backup now. Starts nothing.
pub fn on_backup(sealed: &[u8]) -> bool {
    let tunnel = registry().running.get(&sha256(sealed)).map(Arc::clone);
    tunnel.is_some_and(|t| t.on_backup())
}

/// Give a saved VPN its backup, sealed and open, or take it away. New connections follow at once.
pub fn set_backup(sealed: &[u8], backup: Option<(&[u8], VpnSecret)>) {
    let id = sha256(sealed);
    let mut registry = registry();
    match backup {
        Some((sealed, secret)) => registry.backups.insert(id, (sha256(sealed), Arc::new(secret))),
        None => registry.backups.remove(&id),
    };
}

/// End the tunnel of a VPN that was changed or deleted. Clients still on its port fail, and it is
/// no VPN's backup any more.
pub fn forget(sealed: &[u8]) {
    let id = sha256(sealed);
    let mut registry = registry();
    registry.running.remove(&id);
    registry.backups.retain(|main, (backup, _)| *main != id && *backup != id);
}

/// Open what proxy `id` has sealed, when that is a VPN.
pub fn open_secret(key: &SecretKey, id: i64, sealed: &[u8]) -> Option<VpnSecret> {
    VpnSecret::from_json(&key.decrypt(sealed, &crate::proxy::aad(id)).ok()?)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use super::*;

    const WG: &str = "[Interface]\nPrivateKey = AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=\nAddress = 10.0.0.2/32\n\
        [Peer]\nPublicKey = AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=\nEndpoint = vpn.example:51820\nAllowedIPs = 0.0.0.0/0\n";

    #[test]
    fn a_secret_survives_sealing_and_is_never_a_url() {
        let secret = VpnSecret { kind: Scheme::Wireguard, config: WG.into(), username: None, password: None };
        let back = VpnSecret::from_json(&secret.to_json()).unwrap();
        assert_eq!(back.config, WG);
        assert!(VpnSecret::from_json(b"socks5://a:b@host:1").is_none());
        assert_eq!(back.parse().unwrap().server(), ("vpn.example", 51820));
    }

    #[test]
    fn a_config_that_is_too_long_is_refused() {
        let config = format!("{WG}{}", "#".repeat(CONFIG_MAX));
        let secret = VpnSecret { kind: Scheme::Wireguard, config, username: None, password: None };
        assert!(secret.parse().is_err());
    }

    #[test]
    fn only_vpn_kinds_have_a_config() {
        let secret = VpnSecret { kind: Scheme::Http, config: WG.into(), username: None, password: None };
        assert!(secret.parse().is_err());
    }

    /// A VPN that cannot connect never becomes a direct connection: it is an error at the port.
    #[tokio::test]
    async fn a_dead_vpn_fails_through_the_proxy_door() {
        let free = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap().port();
        let conf = WG.replace("vpn.example:51820", &format!("127.0.0.1:{free}"));
        let secret = VpnSecret { kind: Scheme::Wireguard, config: conf, username: None, password: None };
        let tunnel = Tunnel::start(secret.parse().unwrap()).unwrap();
        let far = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = far.local_addr().unwrap().port();
        let got = crate::proxy::dial(Some(tunnel.endpoint()), "127.0.0.1", port).await;
        assert!(got.is_err());
        assert!(tokio::time::timeout(Duration::from_millis(50), far.accept()).await.is_err(), "went direct");
    }

    fn net() -> Arc<Net> {
        Net::new(&Params { addresses: vec!["10.0.0.2/32".parse().unwrap()], allowed: vec![], dns: vec![], mtu: 1400 })
    }

    fn up(net: &Arc<Net>, settles_in: Duration) -> Status {
        Status::Up { net: Arc::clone(net), settled: Some(Instant::now() + settles_in) }
    }

    /// A saved VPN whose session the test plays.
    fn played(seal: &[u8], status: Status) -> (Arc<Tunnel>, watch::Sender<Status>) {
        let (tx, status) = watch::channel(status);
        let gate = Gate { status, used: Arc::default(), backup: Backup(Some(sha256(seal))) };
        let (endpoint, serve) = door(gate.clone()).unwrap();
        let tunnel = Arc::new(Tunnel { endpoint, gate, tasks: [serve.clone(), serve] });
        registry().running.insert(sha256(seal), Arc::clone(&tunnel));
        (tunnel, tx)
    }

    fn secret() -> VpnSecret {
        VpnSecret { kind: Scheme::Wireguard, config: WG.into(), username: None, password: None }
    }

    #[tokio::test]
    async fn the_backup_serves_while_the_first_does_not_answer_and_gives_way_once_it_has_settled() {
        let (first, second) = (net(), net());
        let (main, status) = played(b"settle-main", up(&first, Duration::ZERO));
        let (_spare, spare) = played(b"settle-spare", up(&second, Duration::ZERO));
        set_backup(b"settle-main", Some((b"settle-spare", secret())));
        let takes = async || main.gate.route().await.unwrap();

        assert!(Arc::ptr_eq(&takes().await, &first));
        assert!(!main.on_backup());
        status.send_replace(Status::Failed(VpnError::Lost));
        assert!(Arc::ptr_eq(&takes().await, &second));
        assert!(main.on_backup() && on_backup(b"settle-main"));
        // A try after a failure is not waited for.
        status.send_replace(Status::Connecting { again: true });
        let started = Instant::now();
        assert!(Arc::ptr_eq(&takes().await, &second));
        assert!(started.elapsed() < Duration::from_secs(1));

        // Back, but it may drop again: only a backup that fails sends traffic to it now.
        status.send_replace(up(&first, SETTLE));
        assert!(Arc::ptr_eq(&takes().await, &second));
        spare.send_replace(Status::Failed(VpnError::Lost));
        assert!(Arc::ptr_eq(&takes().await, &first));
        spare.send_replace(up(&second, Duration::ZERO));
        status.send_replace(up(&first, Duration::ZERO));
        assert!(Arc::ptr_eq(&takes().await, &first));
        assert!(!main.on_backup());
    }

    #[tokio::test]
    async fn a_vpn_without_internet_gives_way_to_a_backup_that_has_it() {
        let (first, second) = (net(), net());
        let offline = |net: &Arc<Net>| Status::Up { net: Arc::clone(net), settled: None };
        let (main, status) = played(b"offline-main", offline(&first));
        // Not up yet: the first is not used just because it is there.
        let (_spare, spare) = played(b"offline-spare", Status::Connecting { again: false });
        set_backup(b"offline-main", Some((b"offline-spare", secret())));
        let takes = async || main.gate.route().await.unwrap();

        let (net, _) = tokio::join!(takes(), async {
            tokio::time::sleep(Duration::from_millis(50)).await;
            spare.send_replace(up(&second, Duration::ZERO))
        });
        assert!(Arc::ptr_eq(&net, &second));
        assert!(main.on_backup());

        // Neither has it: moving gains nothing. Nor is a dead backup any better.
        spare.send_replace(offline(&second));
        assert!(Arc::ptr_eq(&takes().await, &first));
        assert!(!main.on_backup());
        spare.send_replace(Status::Failed(VpnError::Lost));
        assert!(Arc::ptr_eq(&takes().await, &first));
        // One that is up beats one that is not, whatever is thought of it.
        spare.send_replace(offline(&second));
        status.send_replace(Status::Failed(VpnError::Lost));
        assert!(Arc::ptr_eq(&takes().await, &second));

        spare.send_replace(up(&second, Duration::ZERO));
        status.send_replace(up(&first, Duration::ZERO));
        assert!(Arc::ptr_eq(&takes().await, &first));
    }

    #[tokio::test]
    async fn both_down_is_down_and_a_backups_backup_is_not_asked() {
        let (main, _s1) = played(b"chain-main", Status::Failed(VpnError::Unreachable));
        let (_b, _s2) = played(b"chain-spare", Status::Failed(VpnError::Auth));
        let (_c, _s3) = played(b"chain-third", up(&net(), Duration::ZERO));
        set_backup(b"chain-main", Some((b"chain-spare", secret())));
        set_backup(b"chain-spare", Some((b"chain-third", secret())));
        assert_eq!(main.gate.route().await.err(), Some(VpnError::Unreachable));
    }

    #[tokio::test]
    async fn a_backup_taken_away_or_forgotten_is_not_used() {
        let (main, _s1) = played(b"gone-main", Status::Failed(VpnError::Unreachable));
        let (_b, _s2) = played(b"gone-spare", up(&net(), Duration::ZERO));
        set_backup(b"gone-main", Some((b"gone-spare", secret())));
        assert!(main.gate.route().await.is_ok());
        assert!(main.wait_up().await.is_err(), "a test asks the VPN itself");
        set_backup(b"gone-main", None);
        assert!(main.gate.route().await.is_err());
        assert!(!main.on_backup());
        set_backup(b"gone-main", Some((b"gone-spare", secret())));
        forget(b"gone-spare");
        assert!(!main.gate.backup.exists());
        assert!(main.gate.route().await.is_err());
    }
}
