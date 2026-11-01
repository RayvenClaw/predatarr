# Real VPN servers for tests/vpn_live.rs. Nothing here ships: see probe.sh.
FROM alpine:3.22@sha256:2e0b81d60597f449baa56dc25d355367869d2dca4cd57e866f1e2b52af3eb55f
RUN apk add --no-cache openvpn openssl wireguard-tools-wg wireguard-go iproute2 dnsmasq busybox-extras
COPY server.sh /server.sh
ENTRYPOINT ["sh", "/server.sh"]
