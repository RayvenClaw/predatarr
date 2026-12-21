# Contributing

Thank you for looking. Everything here is built and tested in containers, every change leaves a test,
and every changed line keeps to the security checklist below.

## Run things in containers

Nothing is installed on the host. Build, test, lint and format in the images the repository
describes:

```sh
# Rust: fmt, cargo-deny, clippy, tests
docker compose run --rm dev sh docker/check-rust.sh

# Web: install, typecheck, lint (includes the formatter check), tests, bundle budget
docker compose run --rm web sh -c 'pnpm install --frozen-lockfile && pnpm run typecheck \
  && pnpm run lint && pnpm test && pnpm run budget'
```

If a checkout is owned by root, set `PREDATARR_DEV_UID=0 PREDATARR_DEV_GID=0` for those commands.
Run only the test binaries for what you changed while you work
(`cargo test --test it accounts_api::`, `pnpm exec vitest run src/pages/settings`) and the whole gates
before you commit: CI runs the same gates on a release tag.

The end-to-end stack (real Radarr and Sonarr, a browser) is `compose.test.yaml`; its header says how.

## Changes

- One logical change per commit, with an imperative subject of at most 72 characters. The body says why,
  what you rejected and which command proved it.
- Every feature leaves a test, and the test passes in a container. A bug fix leaves a test that fails
  without the fix.
- Update the specification ([docs/SPEC.md](docs/SPEC.md) or a file in [docs/specs/](docs/specs/)) in
  the same change, and the user documentation ([docs/](docs/)) when something a user sees or
  configures changes.
- New API routes are added to the read-only AI API where they help debugging, and to the OpenAPI
  document: `cargo run -q -- openapi > web/src/api/openapi.json`, then the type generator
  (`cargo run -q --example gen_types`).
- A migration takes the next free number in `migrations/`; check `ls migrations | cut -c1-4 | sort |
  uniq -d` prints nothing before you push. Never edit one that has shipped.
- Every new table is `STRICT` (with `WITHOUT ROWID` after it where wanted). Types are `INTEGER`, `REAL`,
  `TEXT`, `BLOB` or `ANY`; flags are `INTEGER` with `CHECK (x IN (0, 1))`, times Unix seconds.
  `tests/db_writes.rs` fails on a table without it, including one a rebuild left loose.
- The web bundle has size budgets (`pnpm run budget`). Load pages and heavy cards on demand. Raise a
  budget only with the reason in the commit message.
- No secret, token, host name, library title or figure from a real install in a tracked file, a test,
  a log line or a commit message.

## Security checklist

Every change keeps to this list:

- **Input**: validate type, length and range at every trust boundary — HTTP, CLI args, env, files, external API responses. Reject on failure.
- **Injection**: parameterised SQL; subprocesses with an argv array, never a shell string; no `eval` of external data.
- **Secrets**: loaded at runtime from env or mounted secret files. Absent from code, images, git, logs and error messages; `.env` stays in `.gitignore`.
- **Auth**: deny by default; authenticate and authorise every endpoint; compare secrets in constant time.
- **Transport**: TLS for anything leaving the host, with certificate verification on.
- **Errors**: users see a generic message; details go to logs, scrubbed of secrets.
- **Containers**: non-root `USER`, `--read-only`, `--cap-drop ALL`, `--security-opt no-new-privileges`, ports bound to `127.0.0.1` unless meant to be public.
- **Memory safety**: no `unsafe` in the product crate; `#![forbid(unsafe_code)]` at both crate roots (`src/lib.rs`, `src/main.rs`) makes the compiler enforce it. Needing it means a vetted dependency, not an `unsafe` block here.
- **Supply chain**: base images pinned by tag and digest; dependencies pinned through a committed lockfile; no `latest`. Web dependencies go through pnpm, pinned by version and hash in `web/package.json`; `web/pnpm-workspace.yaml` sets a release-age gate, a trust policy, no git or tarball subdependencies and blocked install scripts, and the install runs with `--frozen-lockfile`.

## Reporting a security problem

Do not open a public issue. See [SECURITY.md](SECURITY.md).

## License

predatarr is licensed under the [GNU General Public License v3.0](LICENSE) (`GPL-3.0-only`).
By contributing you agree that your contribution is published under the same license.

Code or tables taken from another project need a license that allows use under GPL-3.0, a note in the
file and an entry in [THIRD-PARTY.md](THIRD-PARTY.md).

## Test binaries

Most integration tests are one binary, `it` (`tests/it/main.rs` includes each `tests/<name>.rs` by
path): `cargo test --test it accounts_api::` runs one file, `cargo test --test it` all of them. The
rest stay apart because they need the network or a stack (`*_live`, `e2e*`), are release-mode
benchmarks, or own process-wide state (`panics`, `api_library`, `hunt`, `log_level`, `logs_api`,
`system_api`: the panic hook, the global log subscriber and level). A new test file goes into `it`
(add its `mod` line) unless it needs one of those; if it does, add a `[[test]]` entry to
`Cargo.toml`, because `autotests` is off. Inside `it`, `mod common;` becomes `use crate::common;`.
