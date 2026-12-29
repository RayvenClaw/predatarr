# Notifications

Status: built 2026-11-03 (draft 0.1). Companion to [SPEC.md](../SPEC.md) §1 (Ops, "Later": notifications).

predatarr tells you when something needs a look: by [ntfy](https://ntfy.sh), a webhook or email.
Until now every one of these had to be noticed in the GUI.

## 1. What is told

Each channel picks the events it wants. Nothing is on by default.

| Event | Raised when | Text (counts and the instance name only) |
|---|---|---|
| `items_exhausted` | An item's failed search attempts reach `max_attempts` | "4 items on Sonarr used every search attempt without a fix." |
| `items_fixed` | A hunt's import, or a subtitle from Bazarr, made an item meet its target | "3 items on Sonarr now meet the target." |
| `queue_no_progress` | A download that should be moving has made no progress for `queue_no_progress_after` | "3 downloads in the queue made no progress for a while on Radarr." |
| `queue_action` | Queue automation records a proposal or an automatic action | "Queue automation proposed or took 2 imports or removals on Radarr." |
| `usenet_paused` | A provider's breaker opens after repeated failures | "A Usenet provider was paused after repeated failures." |
| `usenet_back` | A paused provider answers again | "A paused Usenet provider answers again." |
| `backup_failed` | A scheduled database snapshot fails | "… failed: the disk is full." or "… The log says why." |
| `login_locked` | Sign-in, or an account's two-factor codes, locked after repeated failures | "Sign-in was locked after repeated failures (1 time)." |
| `discovery_proposed` | A discovery run leaves more titles waiting for approval than before | "Discovery found 3 titles waiting for approval." |
| `integrity_failed` | The database integrity check (weekly, or run by hand in Settings → System) found damage | "The database integrity check found damage. …" |
| `disk_low` | Free space on the data volume fell under 512 MiB or under the database size (at most once a day while it stays low) | "The data volume is nearly full. …" |
| `library_rotted` | A saved NZB in the library is found partly or wholly gone from Usenet ([nzb-library](nzb-library.md)) | "1 saved NZB in the NZB library can no longer be fully downloaded from Usenet." |
| `instance_paused` | The *arr refused the API key and the instance was paused (`auth`), or 3 hunt cycles in a row got no answer (`unreachable`) | "Sonarr refused the API key and is paused. predatarr tries the key again after 1 h, 6 h, then daily." |
| `instance_back` | A timed key retry was accepted and the pause lifted (`retry`), or the instance answers again after `unreachable` (`reachable`) | "Sonarr accepted the API key again and is no longer paused." |
| `indexer_disabled` | An indexer refused the credentials and waits for its timed retry (told when it goes off, not at each refused retry) | "1 indexer refused the credentials and is tried again later." |
| `arr_health_gate` | The *arr's health list starts holding automatic searches back ([arr-health](arr-health.md) §4; `indexers`, `download_client` or `import`) | "Radarr reports that it cannot search: automatic searches wait." |
| `library_held` | A full sync was not applied: far fewer items (`items`) or many files gone at once (`files`; SPEC §5.1) | "Sonarr reported many files missing at once. The library is not updated until the next sync agrees or you accept it." |
| `certificate_expiring` | The TLS certificate served ends within 14 days (`expiring`) or has ended (`expired`); at most once a day | "The TLS certificate predatarr serves ends within 14 days. Renew it; …" |
| `account_expiring` | The end date typed for an indexer or Usenet account (§8) comes within 14 days, within 3 days, or has passed; once each per date | "1 indexer account ends within 14 days. Renew it, or change the date on the Indexers page." |
| `download_client_held` | The download client linked to an instance is paused (`paused`) or out of disk space (`disk_full`), at the reading where that starts (queue-automation §5.10) | "The download client of Radarr is paused: downloads wait, and so do automatic searches." |

**What a message never holds:** a release, folder, file, movie or series name, a Usenet provider's
name, a user name, an IP address, or any text a remote server sent. The anonymity rule for manual
searches and streams (streaming.md) covers them already; here it holds for everything, because the
message leaves the host, often through a third party (ntfy.sh, a mail provider). Only fixed text,
counts, the instance's own name, and, when `PREDATARR_PUBLIC_ORIGIN` is set, a link to the GUI page.

## 2. Gathering

Events go into a bounded in-memory queue (1024; `raise` never blocks, and a full queue drops the
event). The worker gathers events of one kind and instance for 60 s and sends them as one message
with a count, and sends the same kind and instance at most every 10 minutes; what comes meanwhile
waits and is counted into the next message. A restart loses what is gathered (at most ten minutes'
worth): notifications are a nudge, the GUI stays the record.

A message a channel could not take because something was away (`timeout`, `unreachable`, `busy`,
`server_error`) is sent again 1 min, 5 min, 30 min and 2 h after the failure before it, then dropped. The
network that fails an instance often fails the notification too. Other failures need a person and are not
repeated. At most 100 messages wait, in memory. One whose channel was deleted, switched off or no longer wants
the kind goes, and so does an `instance_paused` once `instance_back` of the same instance is sent. A receiver
that took a message but did not say so in time gets it twice.

## 3. Channels

`notify_channel` (migration 0071). The kind-specific settings are one sealed JSON
(`config_enc`, AAD `notify_channel:<id>`) and are never returned; `summary` is the server's host
(never the ntfy topic, the webhook path, a token or a mail address). At most 20 channels.

| Kind | Settings | Sent as |
|---|---|---|
| `ntfy` | `url` (`https://ntfy.sh/<topic>` or your own server), optional `token` | `POST` of the text; `Title`, `Priority` (high for paused/failed/locked), `Tags`, `Click` (the link) |
| `webhook` | `url`, optional `secret` | `POST` of `{event, title, body, count, instance, urgent, link, at}`; with a secret, `X-Predatarr-Signature: sha256=<hex HMAC-SHA256 of "<X-Predatarr-Timestamp>.<body>">`; the timestamp is that of the try, `at` that of the message |
| `email` | `host`, `port`, `security` (`tls` or `starttls`), optional `username` + `password`, `from`, 1–10 `to` | One plain-text mail, body base64 |

- **Transport:** https only, unless the channel sets `allow_http` (a server on your own network);
  no login inside the URL; redirects are not followed. Mail is TLS from the first byte or
  STARTTLS before anything else is sent; there is no plain-text mail. A STARTTLS server that does not
  offer it is not used, and bytes it sends before the handshake are refused (command injection).
  Certificates are checked against the bundled Mozilla roots, as for indexers and Usenet.
- **Proxies:** a channel may name a saved proxy or VPN (§7.11). Mail goes through `proxy::dial`
  like NNTP, the HTTP kinds through the hardened client built on the proxy. A proxy that cannot be
  used means nothing is sent, never a direct send. A proxy a channel uses cannot be deleted.
- **Results:** each send records `last_sent_at`, or a fixed `last_error` code (`timeout`,
  `unreachable`, `tls`, `proxy_unusable`, `auth_failed`, `rejected`, `busy`, `redirected`,
  `server_error`, `no_starttls`, `auth_unsupported`, `protocol`, `unreadable`). The receiver's own
  answer is never stored or shown: it can echo a token back.

## 4. API

`GET/POST /api/v1/notifications`, `PUT/DELETE /api/v1/notifications/{id}`,
`POST /api/v1/notifications/{id}/test`. `config` is write-only: required on create, omitted on
update to keep the stored one (which must still pass under the new `allow_http`); a channel keeps
its kind. Changes are audited by name only.

## 5. GUI

Settings → Notifications: one card listing the channels (name, kind, server, events, last result),
add/edit in a dialog with a checkbox per event, and a Test button that sends at once and says what
happened in fixed words.

## 6. Not done

Per-event quiet hours, digests, more kinds (Gotify, Discord, Telegram: their webhooks take a
different body; a generic webhook and ntfy cover them through bridges), and an extra CA for a
private mail server.

## 7. Proof

`tests/notify_api.rs` drives the API against wiremock (ntfy headers and token, webhook signature
recomputed, failure codes, secrets never in an answer or the audit log, a used proxy kept);
`src/notify/smtp.rs` tests a scripted TLS server (STARTTLS before login, no STARTTLS offered,
injected answer before TLS, refused login, unknown certificate). `tests/notify_live.rs` (ignored)
ran on 2026-11-03 against Mailpit v1.27.10 (STARTTLS and implicit TLS, delivered and decoded; the
same send without the server's CA refused) and ntfy v2.14.0 (the GUI's Test reached the topic with
its title), all in throwaway containers on an internal network. Unverified: a real mail provider,
ntfy.sh itself, sending through a proxy or VPN to a real server.

## 8. When a paid account ends (2026-11-13)

Indexer and Usenet accounts are paid for a period, and nothing told the user that one was about to
run out: the first sign was an indexer refusing its key or a provider refusing the login. Neither
Newznab nor NNTP says reliably when an account ends, so the date is typed.

- **The date.** An indexer and a Usenet provider each have an optional `account_ends_on`
  (`YYYY-MM-DD`, the last day the account works; 2000-01-01 to 2199-12-31; migration `0123` stores
  it as a day number beside `account_told`). The indexer form and the provider form have the field
  *Account ends on*; `null` removes it. It is part of the indexer's `PUT` (omit to keep the stored
  one) and the provider's `POST`/`PATCH`, is returned with both, and travels in the configuration
  file (`account_ends_on` on an indexer and a provider; absent keeps what is there).
- **The reminder.** Once an hour the dates of enabled indexers and providers are compared with the
  UTC day. The notification `account_expiring` goes out when a date comes within 14 days
  (`indexer_14`, `usenet_14`), within 3 days (`indexer_3`, `usenet_3`) and when the day has passed
  (`indexer_ended`, `usenet_ended`): three messages per date at most. Which of them was sent is
  kept in the database (`account_told`), so a restart or an upgrade does not send it again;
  changing the date starts over. A date typed when it is already near sends the one message that
  fits.
- **The problem.** From 14 days before the date `/system/problems` lists `account_expiring` with
  the indexer's or provider's name and `expiring` or `expired`, a warning in both cases: the date
  is what the user typed, and after a renewal it is the date that is stale, not the account. The
  indexer list and the provider list show the date with the days left from 14 days on.
- **Not done.** Reading the date from the indexer or provider (Newznab has no field every indexer
  fills; NNTP has none at all), and a setting for how early to warn.
