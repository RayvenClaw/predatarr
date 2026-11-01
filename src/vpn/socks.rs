//! The door into a tunnel: SOCKS5 on loopback, as `proxy::socks5` and reqwest speak it. Login is
//! required (RFC 1929) with values made per tunnel, and a connection goes into the tunnel or nowhere.

use std::net::{Ipv4Addr, Ipv6Addr};
use std::time::Duration;

use subtle::ConstantTimeEq;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use super::stack::NetError;
use super::{ConnectFailed, Gate};
use crate::secrets::SecretString;

const VERSION: u8 = 5;
const USER_PASS: u8 = 2;
const NO_METHOD: u8 = 0xff;
const CONNECT: u8 = 1;
const V4: u8 = 1;
const NAME: u8 = 3;
const V6: u8 = 4;
const OK: u8 = 0;
const FAILED: u8 = 1;
const NET_UNREACHABLE: u8 = 3;
const HOST_UNREACHABLE: u8 = 4;
const REFUSED: u8 = 5;
const NOT_SUPPORTED: u8 = 7;
/// The whole greeting; the peer is this process, so it never takes long.
const GREETING: Duration = Duration::from_secs(5);

pub async fn serve(listener: TcpListener, user: SecretString, pass: SecretString, gate: Gate) {
    let login = std::sync::Arc::new((user, pass));
    loop {
        let Ok((tcp, _)) = listener.accept().await else {
            tokio::time::sleep(Duration::from_millis(100)).await;
            continue;
        };
        let _ = tcp.set_nodelay(true);
        let login = std::sync::Arc::clone(&login);
        let gate = gate.clone();
        tokio::spawn(async move {
            let _ = connection(tcp, &login, gate).await;
        });
    }
}

async fn reply(tcp: &mut TcpStream, code: u8) -> std::io::Result<()> {
    tcp.write_all(&[VERSION, code, 0, V4, 0, 0, 0, 0, 0, 0]).await
}

/// The greeting: true when the peer logged in.
async fn logged_in(tcp: &mut TcpStream, login: &(SecretString, SecretString)) -> std::io::Result<bool> {
    let mut head = [0u8; 2];
    tcp.read_exact(&mut head).await?;
    let [version, count] = head;
    let mut methods = vec![0u8; usize::from(count)];
    tcp.read_exact(&mut methods).await?;
    if version != VERSION || !methods.contains(&USER_PASS) {
        tcp.write_all(&[VERSION, NO_METHOD]).await?;
        return Ok(false);
    }
    tcp.write_all(&[VERSION, USER_PASS]).await?;
    let _sub_version = tcp.read_u8().await?;
    let mut user = vec![0u8; usize::from(tcp.read_u8().await?)];
    tcp.read_exact(&mut user).await?;
    let mut pass = vec![0u8; usize::from(tcp.read_u8().await?)];
    tcp.read_exact(&mut pass).await?;
    let same = user.ct_eq(login.0.expose_secret().as_bytes()) & pass.ct_eq(login.1.expose_secret().as_bytes());
    let ok = bool::from(same);
    tcp.write_all(&[1, u8::from(!ok)]).await?;
    Ok(ok)
}

/// The target of a request, or the code to refuse it with.
async fn target(tcp: &mut TcpStream) -> std::io::Result<Result<(String, u16), u8>> {
    let mut head = [0u8; 4];
    tcp.read_exact(&mut head).await?;
    let [_, command, _, kind] = head;
    let host = match kind {
        V4 => {
            let mut ip = [0u8; 4];
            tcp.read_exact(&mut ip).await?;
            Ipv4Addr::from(ip).to_string()
        }
        V6 => {
            let mut ip = [0u8; 16];
            tcp.read_exact(&mut ip).await?;
            Ipv6Addr::from(ip).to_string()
        }
        NAME => {
            let mut name = vec![0u8; usize::from(tcp.read_u8().await?)];
            tcp.read_exact(&mut name).await?;
            String::from_utf8(name).map_err(|_| std::io::ErrorKind::InvalidData)?
        }
        _ => return Ok(Err(NOT_SUPPORTED)),
    };
    let port = tcp.read_u16().await?;
    Ok(if command == CONNECT { Ok((host, port)) } else { Err(NOT_SUPPORTED) })
}

async fn connection(mut tcp: TcpStream, login: &(SecretString, SecretString), gate: Gate) -> std::io::Result<()> {
    let greeting = async {
        if !logged_in(&mut tcp, login).await? {
            return Ok(None);
        }
        target(&mut tcp).await.map(Some)
    };
    let Some(wanted) = tokio::time::timeout(GREETING, greeting).await.map_err(|_| std::io::ErrorKind::TimedOut)??
    else {
        return Ok(());
    };
    let (host, port) = match wanted {
        Ok(target) => target,
        Err(code) => return reply(&mut tcp, code).await,
    };
    match gate.connect(&host, port).await {
        Ok(mut far) => {
            reply(&mut tcp, OK).await?;
            let _ = tokio::io::copy_bidirectional(&mut tcp, &mut far).await;
            Ok(())
        }
        Err(failed) => {
            let code = match failed {
                ConnectFailed::Tunnel(_) => FAILED,
                ConnectFailed::Net(NetError::NoRoute) => NET_UNREACHABLE,
                ConnectFailed::Net(NetError::Dns | NetError::Timeout) => HOST_UNREACHABLE,
                ConnectFailed::Net(NetError::Refused) => REFUSED,
            };
            reply(&mut tcp, code).await
        }
    }
}
