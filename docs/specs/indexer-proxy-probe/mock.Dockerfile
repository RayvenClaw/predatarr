FROM alpine:3.24@sha256:be2656061b536c1883c4034790e21d0a09c5aaaf51968b89368a3c0371ea2c9a
RUN apk add --no-cache python3 openssl
COPY mock.py /mock.py
USER 65532:65532
CMD ["sh", "-euc", "mkdir -p /tmp/tls && cd /tmp/tls && openssl req -x509 -newkey rsa:2048 -nodes -keyout ca.key -out ca.pem -days 2 -subj /CN=probe-ca >/dev/null 2>&1 && openssl req -newkey rsa:2048 -nodes -keyout key.pem -out leaf.csr -subj /CN=mock >/dev/null 2>&1 && printf 'subjectAltName=DNS:mock,DNS:mock.probe.test\\n' > san.ext && openssl x509 -req -in leaf.csr -CA ca.pem -CAkey ca.key -CAcreateserial -out cert.pem -days 2 -extfile san.ext >/dev/null 2>&1 && python3 -u /mock.py"]
