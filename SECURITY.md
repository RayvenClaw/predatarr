# Security

## Reporting a vulnerability

Please report it privately to the maintainer instead of opening a public issue: use the repository
host's private vulnerability report, or write to the address on the maintainer's profile. Say which
version you ran (Settings, System, Status), what you did and what happened. Do not send real keys,
passwords or a copy of a database; a description is enough, and the log you download on the Logs page
has credentials removed.

You will get an answer within a few days. A fix ships as a patch release, and the change log says
what it fixed once users have had time to update.

## Supported versions

Only the newest release receives fixes. Upgrade before reporting something old.

## What predatarr protects, and how

The details are in [docs/SPEC.md](docs/SPEC.md), section 8. In short:

- Every API route needs a signed-in user, an API key or (in forward-auth mode) a trusted proxy;
  the few public routes are listed and tested.
- Passwords are hashed with argon2id; sessions, API keys and the keys of the read-only AI API are
  stored as hashes and compared in constant time; two-factor sign-in is available.
- Stored API keys and passwords are encrypted with a key from the environment or a mounted file,
  never kept in the image, the database or the logs. The key can be rotated (`predatarr rekey`).
- Everything leaving the host uses TLS with the certificate verified, with a few named exceptions
  you switch on yourself (plain http to an *arr on a private network).
- The image is a single static binary on an empty base, runs as a non-root user and works with a
  read-only root file system and all capabilities dropped. The Rust code forbids `unsafe`.
- Logs, the request log and the AI API never name the releases you search for or stream.
- The Android app speaks https only and with your server only, checks the certificate or the key you have compared,
  and keeps an API key of its own, encrypted by the phone's key store. It never keeps your password.
- Dependencies are pinned by lockfile, and checked for advisories and licenses on every build.

## What is outside this

predatarr trusts the machine and network it runs on. Anyone who can read the data volume and the key
can read what predatarr can. Everyone who can sign in is an administrator, except
viewers, who only watch. Run it behind your own access control if it is reachable from places you do
not trust.
