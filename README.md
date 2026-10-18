# predatarr

Language-aware hunting for Radarr and Sonarr: finds movies and episodes that are missing or lack
the audio language, subtitle language or quality you want, and asks the *arr to search for a fix.
See [docs/SPEC.md](docs/SPEC.md).

Status: M0 (foundation). Not usable yet.

## Development

Everything runs in containers; the host needs only Docker.

| Task | Command |
|---|---|
| Rust tests | `docker compose run --rm dev cargo test` |
| Rust lint | `docker compose run --rm dev sh -c 'cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo deny check'` |
| Web tests | `docker compose run --rm web sh -c 'npm ci && npm test'` |
| Web lint | `docker compose run --rm web sh -c 'npm run typecheck && npm run lint'` |
| Web build | `docker compose run --rm web sh -c 'npm ci && npm run build'` |
| Regenerate API types | `docker compose run --rm web npm run gen:api` (after `web/src/api/openapi.json` changes; a test fails on drift) |
| Image smoke test | `docker compose -f compose.test.yaml run --rm smoke && docker compose -f compose.test.yaml down -v` |

The dev containers run as uid 1000. If your checkout belongs to another uid, set
`PREDATARR_DEV_UID` / `PREDATARR_DEV_GID` in the shell that runs `docker compose`.

## License

Copyright (C) 2026 the predatarr authors

predatarr is free software: you can redistribute it and/or modify it under the terms of the
[GNU General Public License, version 3](LICENSE) (`GPL-3.0-only`). It comes WITHOUT ANY WARRANTY; see the license
for details.
