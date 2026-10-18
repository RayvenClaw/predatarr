#!/bin/sh
# Runs inside the `smoke` service of compose.test.yaml against a healthy server.
set -eu
base=http://predatarr:9797
fail() { echo "FAIL: $*" >&2; exit 1; }

# status <wget args...>: print the HTTP status code of a request.
status() { wget -S -q -O /dev/null "$@" 2>&1 | awk '/^  HTTP\//{code=$2} END{print code}'; }

[ "$(wget -q -O- "$base/api/v1/health")" = '{"status":"ok"}' ] || fail "health"
echo "ok   GET /api/v1/health"

[ "$(status "$base/api/v1/auth/me")" = 401 ] || fail "unauthenticated /auth/me is not 401"
echo "ok   GET /api/v1/auth/me without credentials -> 401"

[ "$(status "$base/api/v1/openapi.json")" = 401 ] || fail "openapi.json is not behind auth"
echo "ok   GET /api/v1/openapi.json without credentials -> 401"

password=$(cat /run/secrets/admin_password)
login() {
  wget -S -q -O /dev/null --header "Content-Type: application/json" --header "Origin: $1" \
    --post-data "{\"username\":\"admin\",\"password\":\"$password\"}" "$base/api/v1/auth/login" 2>&1
}
login http://evil.example | grep -q 'HTTP/1.1 403' || fail "cross-origin login was not rejected"
echo "ok   cross-origin login -> 403"
headers=$(login "$base")
echo "$headers" | grep -q 'HTTP/1.1 200' || fail "admin login from the bootstrap secret failed"
echo "$headers" | grep -qi 'set-cookie: predatarr_session=.*HttpOnly; Secure; SameSite=Strict' || fail "session cookie flags"
echo "ok   POST /api/v1/auth/login with the bootstrap password -> 200 + hardened cookie"

page=$(wget -S -q -O- "$base/" 2>&1)
echo "$page" | grep -q '<base href="/"' || fail "GUI index not served"
echo "$page" | grep -qi "content-security-policy: default-src 'self'" || fail "CSP header missing"
echo "ok   GET / serves the GUI with CSP"

echo "smoke: all checks passed"
