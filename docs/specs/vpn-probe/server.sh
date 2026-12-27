#!/bin/sh
# One container, every server: PKI and keys in /lab, shared with the test as client configs. The
# target and its name exist only inside the tunnels, so reaching them proves the path.
set -eu
L=/lab
cd "$L"
ADDR=$(hostname -i | cut -d' ' -f1)

openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 2 -subj /CN=lab-ca \
	-keyout ca.key -out ca.crt 2>/dev/null
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 2 -subj /CN=other-ca \
	-keyout other.key -out other.crt 2>/dev/null
issue() { # name usage
	openssl req -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -subj "/CN=$1" -keyout "$1.key" -out "$1.csr" 2>/dev/null
	printf 'basicConstraints=CA:FALSE\nextendedKeyUsage=%s\n' "$2" >ext
	openssl x509 -req -in "$1.csr" -CA ca.crt -CAkey ca.key -CAcreateserial -days 2 -extfile ext -out "$1.crt" 2>/dev/null
}
issue server.lab serverAuth
issue client.lab clientAuth
openvpn --genkey secret ta.key
printf '#!/bin/sh\n[ "$username" = bob ] && [ "$password" = hunter2 ]\n' >/check.sh
chmod 755 /check.sh

common="--dev-type tun --ca ca.crt --cert server.lab.crt --key server.lab.key --dh none --keepalive 5 30 --verb 3
 --script-security 3 --auth-user-pass-verify /check.sh via-env --username-as-common-name --verify-client-cert optional"
server() { # name net extra...
	name=$1 net=$2
	shift 2
	# shellcheck disable=SC2086
	openvpn --dev "tun-$name" --server "$net" 255.255.255.0 --push "dhcp-option DNS ${net%.0}.1" $common "$@" >"$name.log" 2>&1 &
}
server crypt 10.8.1.0 --proto udp --port 1194 --topology subnet --tls-crypt ta.key --data-ciphers AES-256-GCM
server auth 10.8.2.0 --proto tcp-server --port 1195 --topology net30 --tls-auth ta.key 0 --auth SHA256 --reneg-sec 15 --data-ciphers AES-128-GCM
server plain 10.8.3.0 --proto udp --port 1196 --topology subnet --data-ciphers CHACHA20-POLY1305 --tls-version-max 1.2 --reneg-sec 15
server legacy 10.8.4.0 --proto udp --port 1197 --topology subnet --tls-auth ta.key 0 --auth SHA1 --data-ciphers AES-256-GCM --push "comp-lzo no" --comp-lzo no
# Certificate only: no password script, and a client without a certificate gets nowhere.
openvpn --dev tun-cert --server 10.8.6.0 255.255.255.0 --push "dhcp-option DNS 10.8.6.1" --dev-type tun --ca ca.crt \
	--cert server.lab.crt --key server.lab.key --dh none --keepalive 5 30 --verb 3 --proto udp --port 1198 \
	--topology subnet --data-ciphers AES-256-GCM >cert.log 2>&1 &

client() { # file remote proto extra-lines ca
	{
		printf 'client\ndev tun\nproto %s\nremote %s\nauth-user-pass\nverify-x509-name server.lab name\nup /bin/false\n%b' "$2" "$ADDR $3" "$4"
		printf '<ca>\n'; cat "${5:-ca.crt}"; printf '</ca>\n'
		[ -z "${6:-}" ] || { printf '<%s>\n' "$6"; cat ta.key; printf '</%s>\n' "$6"; }
	} >"$1.ovpn"
}
client crypt udp 1194 '' ca.crt tls-crypt
client auth tcp 1195 'auth SHA256\nkey-direction 1\n' ca.crt tls-auth
client plain udp 1196 ''
client legacy udp 1197 'key-direction 1\ncomp-lzo no\n' ca.crt tls-auth
client wrong-ca udp 1194 '' other.crt tls-crypt
client wrong-wrap udp 1197 'auth SHA256\nkey-direction 1\n' ca.crt tls-auth
sed 's/verify-x509-name server.lab name/verify-x509-name other.lab name/' crypt.ovpn >wrong-name.ovpn
# Its server keeps the default hour, so these rekeys start at the client.
printf 'reneg-sec 15\n' | cat crypt.ovpn - >client-rekey.ovpn
{ sed '/^auth-user-pass$/d; s/ 1196$/ 1198/' plain.ovpn; printf '<cert>\n'; cat client.lab.crt; printf '</cert>\n<key>\n'; cat client.lab.key; printf '</key>\n'; } >cert.ovpn

ip link add wg0 type wireguard 2>/dev/null || { WG_I_PREFER_BUGGY_USERSPACE_TO_POLISHED_KMOD=1 wireguard-go wg0; }
wg genkey >wg-server.key
wg genkey >wg-client.key
wg pubkey <wg-server.key >wg-server.pub
wg pubkey <wg-client.key >wg-client.pub
wg genpsk >wg.psk
wg set wg0 listen-port 51820 private-key wg-server.key peer "$(cat wg-client.pub)" preshared-key wg.psk allowed-ips 10.8.5.2/32
ip address add 10.8.5.1/24 dev wg0
ip link set wg0 up mtu 1420
cat >wg.conf <<C
[Interface]
PrivateKey = $(cat wg-client.key)
Address = 10.8.5.2/32
DNS = 10.8.5.1
PostUp = false
[Peer]
PublicKey = $(cat wg-server.pub)
PresharedKey = $(cat wg.psk)
Endpoint = $ADDR:51820
AllowedIPs = 0.0.0.0/0
PersistentKeepalive = 15
C
sed "s|PrivateKey = .*|PrivateKey = $(cat wg-server.key)|" wg.conf >wg-wrong.conf

until [ -e /sys/class/net/tun-crypt ] && [ -e /sys/class/net/tun-auth ] && [ -e /sys/class/net/tun-plain ] && [ -e /sys/class/net/tun-legacy ] && [ -e /sys/class/net/tun-cert ]; do sleep 0.2; done
sleep 1
head -c 20000000 /dev/urandom >/www-file
mkdir -p /www && mv /www-file /www/big && echo inside >/www/hello
for net in 10.8.1 10.8.2 10.8.3 10.8.4 10.8.5 10.8.6; do
	httpd -p "$net.1:8080" -h /www
	dnsmasq --no-resolv --no-hosts --listen-address="$net.1" --bind-interfaces --port=53 --address="/target.lab/$net.1" --pid-file="/tmp/dns-$net"
done
# An internet of three addresses, the two that predatarr checks included, and a switch that takes it from
# one tunnel while its server goes on answering: /cgi-bin/net?cut-wg0, ?mend-wg0.
for ip in 1.1.1.1 9.9.9.9 203.0.113.9; do ip address add "$ip/32" dev lo; done
httpd -p 1.1.1.1:443 -h /www
httpd -p 9.9.9.9:443 -h /www
httpd -p 203.0.113.9:8080 -h /www
# Local addresses are looked up first unless that rule moves behind ours.
ip rule add pref 1000 lookup local && ip rule del pref 0
mkdir -p /www/cgi-bin
cat >/www/cgi-bin/net <<'C'
#!/bin/sh
printf 'Content-Type: text/plain\n\n'
dev=${QUERY_STRING#*-}
case $QUERY_STRING in cut-*) act=add ;; *) act=del ;; esac
for ip in 1.1.1.1 9.9.9.9 203.0.113.9; do ip rule "$act" pref 500 iif "$dev" to "$ip" blackhole; done
echo done
C
chmod 755 /www/cgi-bin/net
chmod a+r /lab/*
touch ready
tail -f /dev/null
