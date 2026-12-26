//! The VPNs against real servers, not ours (SPEC §7.11). Ignored: they need the lab of
//! `docs/specs/vpn-probe/probe.sh`, which runs them on a network of its own. A target and its name
//! exist only behind each tunnel, so an answer proves that the bytes and the DNS query went through.

use std::path::Path;
use std::time::Duration;

use predatarr::proxy::Scheme;
use predatarr::vpn::{Tunnel, VpnError, VpnSecret};

fn lab(file: &str) -> String {
    let dir = std::env::var("VPN_LAB").unwrap();
    std::fs::read_to_string(Path::new(&dir).join(file)).unwrap()
}

fn ovpn(file: &str, user: Option<&str>, pass: Option<&str>) -> VpnSecret {
    VpnSecret {
        kind: Scheme::Openvpn,
        config: lab(file),
        username: user.map(str::to_owned),
        password: pass.map(str::to_owned),
    }
}

fn wireguard(file: &str) -> VpnSecret {
    VpnSecret { kind: Scheme::Wireguard, config: lab(file), username: None, password: None }
}

fn login(file: &str) -> VpnSecret {
    ovpn(file, Some("bob"), Some("hunter2"))
}

fn client(tunnel: &Tunnel) -> reqwest::Client {
    predatarr::tls::install_provider();
    reqwest::Client::builder()
        .proxy(reqwest::Proxy::all(tunnel.endpoint().url()).unwrap())
        .timeout(Duration::from_secs(120))
        .build()
        .unwrap()
}

/// Up, a name only the tunnel's resolver knows, an address only the tunnel reaches, both by the two
/// paths a real caller takes: reqwest (indexers) and the NNTP dial.
async fn crosses(name: &str, secret: VpnSecret) -> Tunnel2 {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let tunnel = Tunnel::start(secret.parse().unwrap_or_else(|e| panic!("{name}: {e}"))).unwrap();
    tunnel.wait_up().await.unwrap_or_else(|e| panic!("{name}: {e}"));
    let http = client(&tunnel);
    let body = http.get("http://target.lab:8080/hello").send().await.unwrap().text().await.unwrap();
    assert_eq!(body, "inside\n", "{name}");

    let mut raw = predatarr::proxy::dial(Some(tunnel.endpoint()), "target.lab", 8080).await.unwrap();
    raw.write_all(b"GET /hello HTTP/1.0\r\n\r\n").await.unwrap();
    let mut answer = Vec::new();
    raw.read_to_end(&mut answer).await.unwrap();
    assert!(answer.ends_with(b"inside\n"), "{name}");
    println!("ok: {name}");
    Tunnel2(tunnel, http)
}

struct Tunnel2(std::sync::Arc<Tunnel>, reqwest::Client);

async fn fails(name: &str, secret: VpnSecret, want: VpnError) {
    let tunnel = Tunnel::start(secret.parse().unwrap_or_else(|e| panic!("{name}: {e}"))).unwrap();
    assert_eq!(tunnel.wait_up().await.err(), Some(want), "{name}");
    println!("ok: {name}: {want}");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the VPN lab; see the header"]
async fn real_openvpn() {
    crosses("udp, tls-crypt, AES-256-GCM", login("crypt.ovpn")).await;
    crosses("tcp, tls-auth SHA256, AES-128-GCM, net30", login("auth.ovpn")).await;
    crosses("udp, no wrap, ChaCha20, TLS 1.2", login("plain.ovpn")).await;
    crosses("udp, tls-auth SHA1, comp-lzo no", login("legacy.ovpn")).await;
    crosses("client certificate", ovpn("cert.ovpn", None, None)).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the VPN lab; see the header"]
async fn real_openvpn_refusals() {
    fails("wrong password", ovpn("crypt.ovpn", Some("bob"), Some("wrong")), VpnError::Auth).await;
    fails("wrong CA", login("wrong-ca.ovpn"), VpnError::Certificate).await;
    fails("wrong server name", login("wrong-name.ovpn"), VpnError::Certificate).await;
    fails("wrong tls-auth digest", login("wrong-wrap.ovpn"), VpnError::Unreachable).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the VPN lab; see the header"]
async fn real_wireguard() {
    crosses("wireguard", wireguard("wg.conf")).await;
    fails("wrong key", wireguard("wg-wrong.conf"), VpnError::Unreachable).await;
}

/// The first server is not there; the door leads through the other kind of VPN, to the same target.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the VPN lab; see the header"]
async fn a_backup_takes_over() {
    for (name, first, spare) in [
        ("wireguard, then openvpn", wireguard("wg-wrong.conf"), login("crypt.ovpn")),
        ("openvpn, then wireguard", ovpn("crypt.ovpn", Some("bob"), Some("wrong")), wireguard("wg.conf")),
    ] {
        let (main, other) = (format!("{name} main"), format!("{name} spare"));
        predatarr::vpn::set_backup(main.as_bytes(), Some((other.as_bytes(), spare)));
        let tunnel = predatarr::vpn::saved(main.as_bytes(), &first).unwrap();
        let answer = client(&tunnel).get("http://target.lab:8080/hello").send().await.unwrap();
        assert_eq!(answer.text().await.unwrap(), "inside\n", "{name}");
        assert!(tunnel.on_backup() && tunnel.wait_up().await.is_err(), "{name}");
        println!("ok: backup: {name}");
        predatarr::vpn::forget(main.as_bytes());
        predatarr::vpn::forget(other.as_bytes());
    }
}

/// The first server goes on answering, its own network included, but the internet behind it is gone.
/// The lab's switch is on that network, so it still works through the cut tunnel, and only there.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the VPN lab; see the header"]
async fn a_backup_takes_over_from_a_vpn_without_internet() {
    // Both at once: it waits for most of its time.
    tokio::join!(
        loses_the_internet("wireguard", wireguard("wg.conf"), "wg0", "10.8.5.1", login("crypt.ovpn")),
        loses_the_internet("openvpn", login("plain.ovpn"), "tun-plain", "10.8.3.1", login("auth.ovpn")),
    );
}

async fn loses_the_internet(name: &str, first: VpnSecret, device: &str, inside: &str, spare: VpnSecret) {
    let site = "http://203.0.113.9:8080/hello";
    let (main, other) = (format!("{name} cut"), format!("{name} cut spare"));
    predatarr::vpn::set_backup(main.as_bytes(), Some((other.as_bytes(), spare)));
    let tunnel = predatarr::vpn::saved(main.as_bytes(), &first).unwrap();
    let alone = tunnel.alone().unwrap();
    let via = |url: &str| {
        predatarr::tls::install_provider();
        reqwest::Client::builder()
            .proxy(reqwest::Proxy::all(url).unwrap())
            .pool_max_idle_per_host(0)
            .timeout(Duration::from_secs(12))
            .build()
            .unwrap()
    };
    let (any, only) = (via(tunnel.endpoint().url()), via(alone.endpoint().url()));
    let switch = async |to: &str| {
        let url = format!("http://{inside}:8080/cgi-bin/net?{to}-{device}");
        assert_eq!(only.get(url).send().await.unwrap().text().await.unwrap(), "done\n", "{name}");
    };
    let works = async |client: &reqwest::Client| client.get(site).send().await.is_ok_and(|r| r.status().is_success());
    assert!(works(&any).await && !tunnel.on_backup(), "{name}");

    switch("cut").await;
    let cut = std::time::Instant::now();
    while !works(&any).await {
        assert!(cut.elapsed() < Duration::from_secs(60), "{name}: the backup never took over");
    }
    println!("ok: {name}: without internet for {:.0} s, then the backup", cut.elapsed().as_secs_f32());
    assert!(tunnel.on_backup() && tunnel.wait_up().await.is_ok(), "{name}: its session goes on");

    switch("mend").await;
    let mended = std::time::Instant::now();
    while tunnel.on_backup() {
        assert!(works(&any).await, "{name}: nothing fails on the way back");
        assert!(mended.elapsed() < Duration::from_secs(120), "{name}: never came back");
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    assert!(mended.elapsed() > Duration::from_secs(20), "{name}: trusted too soon");
    println!("ok: {name}: back after {:.0} s", mended.elapsed().as_secs_f32());
    predatarr::vpn::forget(main.as_bytes());
    predatarr::vpn::forget(other.as_bytes());
}

/// Either side rekeys every 15 s here. A download that outlives two rekeys must arrive whole.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the VPN lab; see the header"]
async fn a_download_survives_rekeying() {
    for (name, file) in [("tcp", "auth.ovpn"), ("udp", "plain.ovpn"), ("started here", "client-rekey.ovpn")] {
        let t = crosses(name, login(file)).await;
        let started = std::time::Instant::now();
        let mut total = 0u64;
        while started.elapsed() < Duration::from_secs(35) {
            let bytes = t.1.get("http://target.lab:8080/big").send().await.unwrap().bytes().await.unwrap();
            assert_eq!(bytes.len(), 20_000_000, "{name}");
            total += bytes.len() as u64;
        }
        let rate = total as f64 / started.elapsed().as_secs_f64() / 1e6;
        println!("ok: {name}: {total} bytes across rekeys, {rate:.1} MB/s");
        drop(t.0);
    }
}
