#!/bin/sh
# Run the VPN clients against real servers (tests/vpn_live.rs): OpenVPN and WireGuard in a throwaway
# container on an --internal network, the test binary beside it. The server needs NET_ADMIN and
# /dev/net/tun; predatarr needs neither. Everything is removed at the end.
#   sh docs/specs/vpn-probe/probe.sh [test binary filter]
set -eu
cd "$(dirname "$0")"
LAB=predatarr-vpn-lab
cleanup() {
	docker rm -f "$LAB" >/dev/null 2>&1 || true
	docker network rm "$LAB" >/dev/null 2>&1 || true
	docker volume rm "$LAB" >/dev/null 2>&1 || true
	docker rmi "$LAB:local" >/dev/null 2>&1 || true
}
trap cleanup EXIT
cleanup
docker build -q -t "$LAB:local" . >/dev/null
docker network create --internal "$LAB" >/dev/null
docker volume create "$LAB" >/dev/null
docker run -d --name "$LAB" --network "$LAB" --cap-add NET_ADMIN --device /dev/net/tun \
	-v "$LAB":/lab "$LAB:local" >/dev/null
until docker exec "$LAB" test -e /lab/ready; do sleep 1; done
VPN_IMAGE=${VPN_IMAGE:-predatarr-dev:local}
# As the product runs: not root, no capabilities, a read-only disk, no TUN device.
docker run --rm --network "$LAB" --read-only --cap-drop ALL --security-opt no-new-privileges -u 65532:65532 \
	-v predatarr_cargo-target:/target:ro -v "$LAB":/lab:ro -e VPN_LAB=/lab \
	--entrypoint "$VPN_TEST" "$VPN_IMAGE" --ignored --nocapture --test-threads=1 "$@" || {
	docker exec "$LAB" sh -c 'tail -n 15 /lab/*.log'
	exit 1
}
# What the servers actually negotiated: a pass says little without it.
docker exec "$LAB" sh -c "grep -hE 'Data Channel:|Protocol options:' /lab/*.log" | sed 's/^[^ ]* [^ ]* //' | sort | uniq -c
# One per TLS session, so the extra ones are rekeys. crypt's server never starts one itself.
docker exec "$LAB" sh -c "grep -c 'Control Channel:' /lab/crypt.log /lab/auth.log /lab/plain.log"
