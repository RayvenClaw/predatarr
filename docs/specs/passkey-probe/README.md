# Passkeys in a real browser

`passkey.cjs` drives Chromium with a virtual authenticator (CDP `WebAuthn.addVirtualAuthenticator`:
CTAP2, internal, resident keys, user verification) against a running predatarr: it adds a passkey
in Settings with the password, sees the device refuse a second one for the same account, signs
out and in again with the passkey alone, checks the phone-sized page, removes the passkey and sees
it refused. Exit code 1 when a check fails. The unit and integration tests (`webauthn::tests`,
`tests/passkeys.rs`) sign with their own authenticator; this is the proof that a browser's
answers pass the same checks.

WebAuthn needs a site name and a secure context. `http://localhost` is both, so the server runs
with `PREDATARR_TLS=off` and the browser shares its network namespace; nothing is published.

```sh
# 1. A debug server binary and the GUI (any target dir and dist dir of yours).
docker compose run --rm dev cargo build --locked
docker compose run --rm web sh -c 'pnpm install --frozen-lockfile && pnpm exec vite build --outDir /src/web/dist'

# 2. The server: no network, a throwaway data dir, a password made up for the run.
PW="probe-$(head -c 12 /dev/urandom | od -An -tx1 | tr -d ' \n')"
docker run -d --name passkey-probe --network none --read-only --cap-drop ALL \
  --security-opt no-new-privileges --tmpfs /data:mode=0700 --tmpfs /tmp \
  -v predatarr_cargo-target:/target:ro -v "$PWD/web/dist":/web:ro \
  -e PREDATARR_TLS=off -e PREDATARR_DATA_DIR=/data -e PREDATARR_ADMIN_PASSWORD="$PW" \
  predatarr-dev:local sh -c \
  'export PREDATARR_SECRET_KEY=$(/target/debug/predatarr gen-key); exec /target/debug/predatarr serve'

# 3. Chromium beside it (the Playwright image web/e2e-mocked/run.sh pins).
docker run --rm --network container:passkey-probe --cap-drop ALL --security-opt no-new-privileges \
  --ipc host -u 0:0 -e HOME=/tmp -e PASSWORD="$PW" -e SHOTS=/shots \
  -e NODE_PATH=/src/web/node_modules -v "$PWD/docs/specs/passkey-probe":/e2e:ro \
  -v predatarr_web-node-modules:/src/web/node_modules:ro -v /tmp/passkey-shots:/shots \
  -w /src/web mcr.microsoft.com/playwright:v1.64.1-noble@sha256:7852dc5a7d72f5fe458a597d690f6c42fbc8e9e26ddfa95f8e6ef552558d9bbf \
  node /e2e/passkey.cjs

# 4. Remove what was created.
docker rm -f passkey-probe
```

## What it showed (2026-11-13)

All ten checks passed in the Playwright Chromium build: the credential Chromium's authenticator
made (ES256, discoverable, for `localhost`) was accepted, a second one was refused by the device
through `excludeCredentials`, the passkey alone opened a session, and after removal the same
credential got the generic refusal. Not covered: a real platform authenticator (Windows Hello,
Touch ID, Android), Safari and Firefox, a hardware security key, and a page under https with a
real certificate.
