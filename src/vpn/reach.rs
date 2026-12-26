//! Whether the internet is behind a VPN whose server answers.
//!
//! What goes through the tunnel says so most of the time, and for free: as long as anything on the
//! internet answers, nothing is asked. Only when a connection fails or is slow, and nothing else has
//! answered since it began, are two public addresses asked through the tunnel, by a bare TCP
//! handshake with no data in it. Only a VPN that has a backup or is one is ever asked about: for any
//! other the answer would change nothing.

use std::convert::Infallible;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::watch;
use tokio::time::{Instant, sleep, timeout};

use super::stack::Net;
use super::{Backup, SETTLE, Status};

/// Cloudflare's and Quad9's resolvers, the two a tunnel without DNS servers asks anyway
/// ([`super::FALLBACK_DNS`]). Two operators, so that neither one's outage looks like the VPN's; by
/// address, so that no lookup is needed.
const V4: [IpAddr; 2] = [IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1)), IpAddr::V4(Ipv4Addr::new(9, 9, 9, 9))];
/// The same two, for a tunnel that has only IPv6.
const V6: [IpAddr; 2] = [
    IpAddr::V6(Ipv6Addr::new(0x2606, 0x4700, 0x4700, 0, 0, 0, 0, 0x1111)),
    IpAddr::V6(Ipv6Addr::new(0x2620, 0xfe, 0, 0, 0, 0, 0, 0xfe)),
];
/// Not 53, which many VPNs answer themselves.
const PORT: u16 = 443;
const ANSWER: Duration = Duration::from_secs(5);
/// Checks that must fail in a row, and the wait between them: a short gap is no reason to switch.
const TRIES: u32 = 2;
const BETWEEN: Duration = Duration::from_secs(5);
/// After a check that passed, the next one waits this long: one dead indexer is not worth more.
const QUIET: Duration = Duration::from_secs(30);
/// Between checks of a VPN that has no internet, while something wants it.
const RECHECK: Duration = Duration::from_secs(30);
/// One that loses the internet again this soon after it came back must then stay back twice as long
/// before it is trusted, up to [`HOLD_MAX`].
const STEADY: Duration = Duration::from_secs(10 * 60);
const HOLD_MAX: Duration = Duration::from_secs(8 * 60);

/// What is known of one VPN, kept from session to session.
pub(super) struct Reach {
    lost: bool,
    /// How long it must have had the internet back before new connections return.
    hold: Duration,
    returned: Option<Instant>,
}

impl Default for Reach {
    fn default() -> Self {
        Self { lost: false, hold: SETTLE, returned: None }
    }
}

impl Reach {
    pub(super) fn is_lost(&self) -> bool {
        self.lost
    }

    /// Keep `status` true for as long as the session runs.
    pub(super) async fn watch(&mut self, net: &Arc<Net>, status: &watch::Sender<Status>, backup: Backup) -> Infallible {
        loop {
            if self.lost {
                self.returns(net, backup).await;
                self.lost = false;
                self.returned = Some(Instant::now());
                show(status, net, Some(Instant::now()));
                tracing::info!("a VPN has internet again");
            }
            net.doubted().await;
            if !backup.matters() {
                continue;
            }
            if is_there(net).await {
                sleep(QUIET).await;
                continue;
            }
            let soon = self.returned.is_some_and(|at| at.elapsed() < STEADY);
            self.hold = if soon { self.hold.saturating_mul(2).min(HOLD_MAX) } else { SETTLE };
            self.lost = true;
            show(status, net, None);
            tracing::warn!("a VPN's server answers, but there is no internet behind it");
        }
    }

    /// Wait until the internet has been back for long enough, or until nothing depends on it.
    async fn returns(&self, net: &Arc<Net>, backup: Backup) {
        let mut back: Option<Instant> = None;
        let mut asked = Instant::now();
        while backup.matters() {
            // Traffic that got through since the last look is as good as a check.
            let there = net.heard_since(asked) || answers(net).await;
            asked = Instant::now();
            back = there.then(|| back.unwrap_or(asked));
            if back.is_some_and(|since| since.elapsed() >= self.hold) {
                return;
            }
            sleep(RECHECK).await;
        }
    }
}

fn show(status: &watch::Sender<Status>, net: &Arc<Net>, settled: Option<Instant>) {
    status.send_replace(Status::Up { net: Arc::clone(net), settled });
}

/// Whether the internet is there, after a doubt. "No" takes more than one failed check.
async fn is_there(net: &Arc<Net>) -> bool {
    let began = Instant::now();
    for again in 0..TRIES {
        if again > 0 {
            sleep(BETWEEN).await;
        }
        if net.heard_since(began) || answers(net).await || net.heard_since(began) {
            return true;
        }
    }
    false
}

/// Knock at both addresses at once. A tunnel that may not go there cannot be asked, and is trusted.
async fn answers(net: &Arc<Net>) -> bool {
    let Some([a, b]) = [V4, V6].into_iter().find(|pair| pair.iter().all(|ip| net.routes_to(*ip))) else {
        return true;
    };
    let either = async {
        let (mut a, mut b) = (std::pin::pin!(net.knock(a, PORT)), std::pin::pin!(net.knock(b, PORT)));
        tokio::select! {
            true = &mut a => true,
            true = &mut b => true,
            else => false,
        }
    };
    timeout(ANSWER, either).await.unwrap_or(false)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use tokio::io::AsyncReadExt;
    use tokio::sync::mpsc;

    use super::*;
    use crate::vpn::stack::NetError;
    use crate::vpn::{Params, VpnSecret, sha256};

    const SITE: &str = "203.0.113.9";

    /// A session whose server always answers, and an internet behind it that can be cut off.
    struct Lab {
        net: Arc<Net>,
        status: watch::Receiver<Status>,
        cut: Arc<AtomicBool>,
        /// Packets that left through the tunnel.
        sent: Arc<AtomicUsize>,
    }

    /// `internet` is what exists out there. With `paired`, the VPN has a backup of that name.
    fn lab(internet: [&str; 2], allowed: &[&str], paired: Option<&str>) -> Lab {
        let params = |addresses: &[&str], allowed: &[&str]| Params {
            addresses: addresses.iter().map(|a| format!("{a}/32").parse().unwrap()).collect(),
            allowed: allowed.iter().map(|a| a.parse().unwrap()).collect(),
            dns: vec![],
            mtu: 1400,
        };
        let net = Net::new(&params(&["10.0.0.2"], allowed));
        let far = Net::new(&params(&internet, &[]));
        let (out, mut from_net) = mpsc::channel::<Vec<u8>>(1024);
        let (to_far, far_in) = mpsc::channel(1024);
        let (far_out, net_in) = mpsc::channel(1024);
        tokio::spawn(Arc::clone(&net).run(net_in, out));
        tokio::spawn(Arc::clone(&far).run(far_in, far_out));
        let (cut, sent) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicUsize::new(0)));
        let (gone, count) = (Arc::clone(&cut), Arc::clone(&sent));
        tokio::spawn(async move {
            while let Some(packet) = from_net.recv().await {
                count.fetch_add(1, Ordering::Relaxed);
                if !gone.load(Ordering::Relaxed) {
                    let _ = to_far.send(packet).await;
                }
            }
        });
        for _ in 0..4 {
            let far = Arc::clone(&far);
            tokio::spawn(async move {
                loop {
                    let _ = far.listen(PORT).read(&mut [0u8; 8]).await;
                }
            });
        }
        let backup = paired.map_or(Backup::NONE, |name| {
            let spare = VpnSecret {
                kind: crate::proxy::Scheme::Wireguard,
                config: String::new(),
                username: None,
                password: None,
            };
            crate::vpn::set_backup(name.as_bytes(), Some((format!("{name} spare").as_bytes(), spare)));
            Backup(Some(sha256(name.as_bytes())))
        });
        let (tx, status) = watch::channel(Status::Up { net: Arc::clone(&net), settled: Some(Instant::now()) });
        let watched = Arc::clone(&net);
        tokio::spawn(async move { Reach::default().watch(&watched, &tx, backup).await });
        Lab { net, status, cut, sent }
    }

    impl Lab {
        async fn visit(&self, host: &str) -> Result<(), NetError> {
            self.net.connect(host, PORT).await.map(|_| ())
        }

        fn cut(&self, cut: bool) {
            self.cut.store(cut, Ordering::Relaxed);
        }

        /// How long until the VPN counts as working, or as having no internet.
        async fn until(&mut self, works: bool) -> Duration {
            let began = Instant::now();
            timeout(Duration::from_secs(3600), self.status.wait_for(|s| s.works() == works)).await.unwrap().unwrap();
            began.elapsed()
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_lost_internet_is_noticed_and_trusted_again_only_once_it_stays() {
        let mut lab = lab(["1.1.1.1", SITE], &[], Some("reach-back"));
        lab.visit(SITE).await.unwrap();
        sleep(Duration::from_secs(1)).await;
        lab.cut(true);
        let (failed, noticed) = tokio::join!(lab.net.connect(SITE, PORT), async {
            let mut status = lab.status.clone();
            let began = Instant::now();
            timeout(Duration::from_secs(60), status.wait_for(|s| !s.works())).await.unwrap().unwrap();
            began.elapsed()
        });
        assert_eq!(failed.err(), Some(NetError::Timeout));
        assert!(noticed > Duration::from_secs(10) && noticed < Duration::from_secs(25), "{noticed:?}");

        sleep(Duration::from_secs(300)).await;
        assert!(!lab.status.borrow().works());
        lab.cut(false);
        let first = lab.until(true).await;
        assert!(first >= SETTLE && first <= SETTLE + RECHECK * 2, "{first:?}");

        // Lost again at once: this one keeps dropping, so it waits twice as long.
        sleep(Duration::from_secs(1)).await;
        lab.cut(true);
        assert!(lab.visit(SITE).await.is_err());
        lab.until(false).await;
        lab.cut(false);
        let second = lab.until(true).await;
        assert!(second >= SETTLE * 2, "{second:?}");
    }

    #[tokio::test(start_paused = true)]
    async fn a_short_gap_is_no_reason_to_switch() {
        let mut lab = lab(["1.1.1.1", SITE], &[], Some("reach-gap"));
        lab.cut(true);
        let (_, ()) = tokio::join!(lab.net.connect(SITE, PORT), async {
            sleep(Duration::from_secs(8)).await;
            lab.cut(false);
        });
        assert!(timeout(Duration::from_secs(120), lab.until(false)).await.is_err());
    }

    /// One dead site, and only one of the two addresses there: still the internet. And it is asked
    /// about once, however often that site is tried.
    #[tokio::test(start_paused = true)]
    async fn a_dead_site_is_not_a_dead_vpn_and_is_not_checked_each_time() {
        let mut lab = lab(["9.9.9.9", SITE], &[], Some("reach-site"));
        assert!(lab.visit("203.0.113.50").await.is_err());
        assert!(lab.net.heard_since(Instant::now() - Duration::from_secs(9)), "the check passed");
        let heard = Instant::now();
        assert!(lab.visit("203.0.113.50").await.is_err());
        assert!(!lab.net.heard_since(heard), "asked again too soon");
        assert!(timeout(Duration::from_secs(120), lab.until(false)).await.is_err());
        assert_eq!(lab.net.open_connections(), 0, "a check is not a use of the tunnel");
    }

    /// Where both addresses are blocked, what gets through is proof enough.
    #[tokio::test(start_paused = true)]
    async fn traffic_that_gets_through_outweighs_a_failed_check() {
        let mut lab = lab(["203.0.113.8", SITE], &[], Some("reach-blocked"));
        let (_, ()) = tokio::join!(lab.net.connect("203.0.113.50", PORT), async {
            for _ in 0..10 {
                sleep(Duration::from_secs(4)).await;
                lab.net.connect(SITE, PORT).await.unwrap();
            }
        });
        assert!(timeout(Duration::from_secs(60), lab.until(false)).await.is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn nothing_is_asked_without_a_reason_a_backup_and_a_route() {
        let idle = lab(["1.1.1.1", SITE], &[], Some("reach-idle"));
        sleep(Duration::from_secs(600)).await;
        assert_eq!(idle.sent.load(Ordering::Relaxed), 0);

        let mut alone = lab(["1.1.1.1", SITE], &[], None);
        assert!(alone.visit("203.0.113.50").await.is_err());
        sleep(Duration::from_secs(60)).await;
        assert!(!alone.net.heard_since(Instant::now() - Duration::from_secs(600)), "a check was sent");
        assert!(timeout(Duration::from_secs(60), alone.until(false)).await.is_err());

        let mut split = lab(["1.1.1.1", SITE], &["203.0.113.0/24"], Some("reach-split"));
        assert!(split.visit("203.0.113.50").await.is_err());
        assert!(timeout(Duration::from_secs(60), split.until(false)).await.is_err());

        // A dead machine on the VPN's own network says nothing about the internet.
        let inner = lab(["1.1.1.1", SITE], &[], Some("reach-inner"));
        assert!(inner.visit("10.0.0.77").await.is_err());
        sleep(Duration::from_secs(60)).await;
        assert!(!inner.net.heard_since(Instant::now() - Duration::from_secs(600)), "a check was sent");
    }
}
