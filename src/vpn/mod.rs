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

pub mod openvpn;
pub mod socks;
pub mod stack;
pub mod wireguard;

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use ipnet::IpNet;
use serde::{Deserialize, Serialize};
use tokio::sync::{Notify, mpsc, watch};
use tokio::task::AbortHandle;
use zeroize::{Zeroize, Zeroizing};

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

    async fn run(self, pipe: Pipe) -> VpnError {
        match self {
            Self::Wireguard(s) => s.run(pipe).await,
            Self::Openvpn(s) => s.run(pipe).await,
        }
    }
}

#[derive(Clone)]
enum Status {
    Idle,
    Connecting,
    Up(Arc<Net>),
    Failed(VpnError),
}

/// One VPN: its loopback port, and a session that comes up when something wants it and closes when
/// nothing has for a while. The port stays the same, so clients built on it stay valid.
pub struct Tunnel {
    endpoint: Endpoint,
    status: watch::Receiver<Status>,
    used: Arc<Used>,
    tasks: [AbortHandle; 2],
}

#[derive(Default)]
struct Used {
    last: AtomicU64,
    wanted: Notify,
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

        let (tx, rx) = watch::channel(Status::Idle);
        let used = Arc::new(Used::default());
        let supervise = tokio::spawn(supervise(config, tx, Arc::clone(&used)));
        let gate = Gate { status: rx.clone(), used: Arc::clone(&used) };
        let serve = tokio::spawn(socks::serve(listener, user, pass, gate));
        Ok(Arc::new(Self { endpoint, status: rx, used, tasks: [supervise.abort_handle(), serve.abort_handle()] }))
    }

    /// The `socks5h` proxy this tunnel is to everything that uses it.
    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }

    /// Wait for the tunnel to come up: nothing, or why it did not.
    pub async fn wait_up(&self) -> Result<(), VpnError> {
        let gate = Gate { status: self.status.clone(), used: Arc::clone(&self.used) };
        gate.net().await.map(|_| ())
    }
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
}

impl Gate {
    async fn net(&self) -> Result<Arc<Net>, VpnError> {
        self.used.touch();
        let mut status = self.status.clone();
        if matches!(*status.borrow(), Status::Failed(_)) {
            // A try is due; a caller should see that one, not the last one's result.
            let _ = tokio::time::timeout(Duration::from_millis(200), status.changed()).await;
        }
        let wait = status.wait_for(|s| matches!(s, Status::Up(_) | Status::Failed(_)));
        let seen = tokio::time::timeout(UP_TIMEOUT, wait).await.map_err(|_| VpnError::Unreachable)?;
        match &*seen.map_err(|_| VpnError::Local)? {
            Status::Up(net) => Ok(Arc::clone(net)),
            Status::Failed(e) => Err(*e),
            Status::Idle | Status::Connecting => Err(VpnError::Local),
        }
    }

    pub async fn connect(&self, host: &str, port: u16) -> Result<TcpConn, ConnectFailed> {
        let net = self.net().await.map_err(ConnectFailed::Tunnel)?;
        net.connect(host, port).await.map_err(ConnectFailed::Net)
    }
}

pub enum ConnectFailed {
    Tunnel(VpnError),
    Net(NetError),
}

async fn supervise(config: Config, status: watch::Sender<Status>, used: Arc<Used>) {
    let mut wait = RETRY_MIN;
    loop {
        if used.idle_for() >= IDLE || used.last.load(Ordering::Relaxed) == 0 {
            status.send_replace(Status::Idle);
            used.wanted.notified().await;
        }
        status.send_replace(Status::Connecting);
        let (session, params) = match Session::open(&config).await {
            Ok(opened) => opened,
            Err(e) => {
                tracing::warn!(error = %e, "a VPN did not connect");
                status.send_replace(Status::Failed(e));
                tokio::time::sleep(wait).await;
                wait = wait.saturating_mul(2).min(RETRY_MAX);
                continue;
            }
        };
        wait = RETRY_MIN;
        tracing::info!("a VPN connected");

        let (to_stack, from_session) = mpsc::channel(QUEUE);
        let (to_session, from_stack) = mpsc::channel(QUEUE);
        let net = Net::new(&params);
        status.send_replace(Status::Up(Arc::clone(&net)));
        let ended = tokio::select! {
            e = session.run(Pipe { to_stack, from_stack }) => Some(e),
            () = Arc::clone(&net).run(from_session, to_session) => Some(VpnError::Local),
            () = closes_when_idle(&net, &used) => None,
        };
        // Every open connection fails here; nothing can carry on outside the tunnel.
        net.kill();
        match ended {
            Some(e) => {
                tracing::warn!(error = %e, "a VPN went down");
                status.send_replace(Status::Failed(e));
                tokio::time::sleep(RETRY_MIN).await;
            }
            None => {
                tracing::info!("a VPN closed: nothing used it");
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

/// Running tunnels by what is sealed, so a changed config can never reach one started from the old.
static TUNNELS: LazyLock<Mutex<HashMap<[u8; 32], Arc<Tunnel>>>> = LazyLock::new(Mutex::default);

fn tunnels() -> std::sync::MutexGuard<'static, HashMap<[u8; 32], Arc<Tunnel>>> {
    TUNNELS.lock().unwrap_or_else(|e| e.into_inner())
}

/// The tunnel of a saved VPN. `None`: its config cannot be used, and neither can what names it.
pub fn saved(sealed: &[u8], secret: &VpnSecret) -> Option<Arc<Tunnel>> {
    let id = sha256(sealed);
    let mut running = tunnels();
    if let Some(tunnel) = running.get(&id) {
        return Some(Arc::clone(tunnel));
    }
    let config = secret.parse().map_err(|e| tracing::error!(error = e, "a saved VPN config cannot be used")).ok()?;
    let tunnel = Tunnel::start(config).ok()?;
    running.insert(id, Arc::clone(&tunnel));
    Some(tunnel)
}

/// End the tunnel of a VPN that was changed or deleted. Clients still on its port fail.
pub fn forget(sealed: &[u8]) {
    tunnels().remove(&sha256(sealed));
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
}
