# Development

How to build, test and release predatarr. What a change must keep to is in [CONTRIBUTING.md](../CONTRIBUTING.md).

Everything runs in containers. The host needs only Docker with Compose.

## Where things are

| Path | What is there |
|---|---|
| `src/` | The server, in Rust: `hunt/` (the hunt), `rules.rs` (targets), `arr/` (Radarr and Sonarr), `indexers/`, `titles/`, `filter/`, `queue/`, `discover/`, `usenet/`, `vfs/`, `remux/` and `stream/` (streaming), `http/` (API), `db/` (queries) |
| `migrations/` | The database schema, one file per change |
| `web/` | The web interface, in React and TypeScript |
| `android/` | The Android app, in Kotlin with Jetpack Compose, see [below](#the-android-app) |
| `tests/` | Integration tests, with recorded answers of real Radarr and Sonarr in `tests/fixtures/` |
| `docs/SPEC.md`, `docs/specs/` | The specification, and one file per feature with the decisions behind it |
| `docs/design/DESIGN.md` | How the interface looks and behaves |
| `wiki/` | The pages of the [GitHub wiki](https://github.com/RayvenClaw/predatarr/wiki), see [below](#the-wiki) |
| `docker/` | The development images and the checks |

## Common tasks

| Task | Command |
|---|---|
| All Rust checks (format, licenses, clippy, tests) | `docker compose run --rm dev sh docker/check-rust.sh` |
| One Rust test file | `docker compose run --rm dev cargo test --test it accounts_api::` |
| All web checks | `docker compose run --rm web sh -c 'pnpm install --frozen-lockfile && pnpm run typecheck && pnpm run lint && pnpm test && pnpm run budget'` |
| One web test folder | `docker compose run --rm web pnpm exec vitest run src/pages/settings` |
| Build the interface | `docker compose run --rm web sh -c 'pnpm install --frozen-lockfile && pnpm run build'` |
| Write the time zones again | `cargo run -q --example gen_time_zones > /tmp/zones && mv /tmp/zones src/time_zones.txt`, on a Debian or Ubuntu with the newest `tzdata` |
| Write the API types again | `docker compose run --rm dev cargo run -q --example gen_types`, after `web/src/api/openapi.json` changed (a test fails when they differ) |
| Build the image | `docker build -t predatarr:local .` |

The development containers run as uid 1000. If your checkout belongs to another uid, set `PREDATARR_DEV_UID` and
`PREDATARR_DEV_GID` in the shell that runs `docker compose`.

## End-to-end tests

They run the real image, and real Radarr and Sonarr, from `compose.test.yaml`:

| What | Command |
|---|---|
| The image starts, hardened, and answers | `docker compose -f compose.test.yaml run --rm smoke` |
| Radarr and Sonarr import a generated library, predatarr reports the expected findings | `docker compose -f compose.test.yaml run --rm e2e` |
| The interface in a browser, after the line above | `docker compose -f compose.test.yaml run --rm ui` |
| Radarr and Sonarr search through the indexer proxy | `docker compose -f compose.test.yaml run --rm e2e-indexers` |
| Radarr finds a release by its German title | `docker compose -f compose.test.yaml run --rm e2e-titles` |
| Discovery against the live sources (needs the internet) | `docker compose -f compose.test.yaml run --rm e2e-discover` |
| Clean up | `docker compose -f compose.test.yaml down -v` |

Layout checks of every page, on phones too, without a server: [web/e2e-mocked](../web/e2e-mocked/README.md).

## The Android app

`android/` is a Gradle project of one module. In `at.linuxio.predatarr`, `data/` speaks with the server and keeps the
sign-in, `ui/` has the pages, and `notify/` the notifications. It uses the server's public API only.

| Task | Command |
|---|---|
| Lint and all tests | `sh android/scripts/run.sh sh scripts/check.sh` |
| One test class | `sh android/scripts/run.sh ./gradlew :app:testDebugUnitTest --tests '*ScreenTest'` |
| A picture of every page | the same, with `-Pscreenshots=/src/android/build/pages` |
| An APK to try out | `sh android/scripts/run.sh ./gradlew :app:assembleDebug`, then `android/app/build/outputs/apk/debug/app-debug.apk`; it installs beside the released app |

The tests need no phone. They run against an invented server (`Example.kt`), which answers with titles of its own or with
what `Sample.kt` makes from `web/src/api/openapi.json`, and which fails the test when a request does not fit that
description. `ScreenTest` does what people do, `TourTest` opens every page and taps everything on it, `AccessTest`
measures what can be tapped, and `ContractTest` holds every field the app reads against the API. `ServerTest` and one part of
`TourTest` ask a server that runs. They are skipped unless one is named, with
`-Pserver=https://... -PserverUser=... -PserverPassword=...`, and that server needs a Sonarr or Radarr.

`data/gen/Types.kt` is written by `python3 android/scripts/wire.py`: it holds every type of the API that a source file
names, as long as that file imports `data.gen`. Run it after `web/src/api/openapi.json` changed, or when a page needs another type.
`SettingsTable.kt` has the settings of an instance in the words of `web/src/pages/instances/settingsSpec.ts`; a test
fails when a setting is missing. The shaders of the player are those in `web/src/pages/watch/shaders/glsl`.

The icons in `Icons.kt` are Lucide's, as in the web interface. The names of states in `Codes.kt` are those of the web
interface: change both together.

## The wiki

The [wiki](https://github.com/RayvenClaw/predatarr/wiki) is the guide for people who run predatarr: first steps, recipes
and answers. `docs/` stays the reference. Edit its pages in `wiki/`, not on the website: when a change there reaches
`main`, `.github/workflows/wiki.yaml` publishes the folder and replaces what the wiki held. A file's name is the page's
title, with dashes for spaces, and a new page also goes into `_Sidebar.md`.

## Releases

`.github/workflows/container.yaml` runs on GitHub, only when a `v*` tag is pushed:

```sh
git tag v1.0.0 && git push origin v1.0.0
```

It runs the Rust and the web checks, and builds and smoke-tests the image beside them. When all of that passes, it
publishes the tested image as `:v1.0.0`, `:latest` and `:sha-<commit>`, with a provenance attestation and an SBOM.

The workflow names no owner. Where the image goes is read from the repository's *Settings → Secrets and variables →
Actions*, and none of these has to be set:

| Name | Kind | What it is | Without it |
|---|---|---|---|
| `REGISTRY` | variable | the registry's host, without `https://` | `ghcr.io`, GitHub's own registry |
| `IMAGE_NAME` | variable | the image's name there, without a tag | `<owner>/<repository>` |
| `REGISTRY_USER` | variable | who signs in | whoever pushed the tag |
| `REGISTRY_TOKEN` | secret | their password or access token | the token GitHub gives each run, for `ghcr.io` only |

Any registry but `ghcr.io` therefore needs `REGISTRY_TOKEN`: GitHub's own token is sent to no other. The registry and
the name become lower case. A value that cannot be right fails the image job before it builds anything, and nothing is
published.

If the image of the first release on `ghcr.io` cannot be pulled without signing in, make it public once: open the
package from the repository's page, then *Package settings → Change visibility*.

### The app's signing key

`.github/workflows/android.yaml` runs on the same tag, beside the image. It checks the app, builds and signs it, and
attaches `predatarr-v1.0.0.apk` with its checksum to the tag's release, which it makes if there is none. The tag has to
look like `v1.2.3` or `v1.2.3-rc.1`. If it fails, the image is still published. By hand (*Actions → android → Run
workflow*) it runs the same checks and builds an unsigned APK, without the key.

It needs two repository secrets (*Settings → Secrets and variables → Actions → Secrets*), and without them it fails at
once and says so:

| Name | What it is |
|---|---|
| `ANDROID_KEYSTORE_BASE64` | the keystore, as base64 |
| `ANDROID_KEYSTORE_PASSWORD` | its password |

Make the key once:

```sh
sh android/scripts/new-signing-key.sh ~/predatarr-key
```

The directory then holds `predatarr.p12` and two files named like the secrets, with what each gets. A keystore of your
own works too, if it holds one key with the keystore's password (`base64 -w0 my.p12`). **Keep a copy of the directory.**
Android installs an update only over an app signed with the same key; if it is lost, everybody has to remove the app and
install it anew.
