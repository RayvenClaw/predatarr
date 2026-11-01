//! The tunnels against a real proxy, not ours (SPEC §7.11). Ignored: it needs one. Run the test
//! binary on a Docker network beside gost, with the target's name in `LIVE_TARGET`:
//!
//!   docker network create --internal proxy-live
//!   docker run -d --rm --name gost --network proxy-live ginuerzh/gost:2.12.0 \
//!     -L 'socks5://bob:hunter2@:1080' -L 'http://bob:hunter2@:8080'
//!   docker run --rm --network proxy-live --hostname target -e LIVE_TARGET=target \
//!     -e LIVE_PROXIES='socks5h://bob:hunter2@gost:1080 http://bob:hunter2@gost:8080' \
//!     <image with the test binary> <test binary> --ignored --nocapture

use predatarr::proxy::{DialError, Endpoint, dial};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const PORT: u16 = 4433;

#[tokio::test]
#[ignore = "needs a real proxy; see the header"]
async fn tunnels_through_a_real_proxy() {
    let target = std::env::var("LIVE_TARGET").unwrap();
    let proxies = std::env::var("LIVE_PROXIES").unwrap();
    let listener = TcpListener::bind(("0.0.0.0", PORT)).await.unwrap();
    tokio::spawn(async move {
        while let Ok((mut tcp, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buf = [0u8; 4];
                if tcp.read_exact(&mut buf).await.is_ok() {
                    let _ = tcp.write_all(b"pong").await;
                }
            });
        }
    });
    for url in proxies.split_whitespace() {
        let good = Endpoint::parse(url).unwrap();
        let mut stream = dial(Some(&good), &target, PORT).await.unwrap_or_else(|e| panic!("{good:?}: {e}"));
        stream.write_all(b"ping").await.unwrap();
        let mut answer = [0u8; 4];
        stream.read_exact(&mut answer).await.unwrap();
        assert_eq!(&answer, b"pong", "{good:?}");

        let wrong = Endpoint::parse(&url.replace("hunter2", "wrong")).unwrap();
        assert_eq!(dial(Some(&wrong), &target, PORT).await.err(), Some(DialError::ProxyAuth), "{good:?}");
        println!("ok: {good:?}");
    }
}
