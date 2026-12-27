Everything the interface does goes through an API. The full reference and an OpenAPI document are in your own predatarr, under **Settings → Users and keys**.

## API keys

For scripts. A key can be read-only and can expire. Send it as `X-Api-Key`:

```sh
curl -sS --cacert ca.pem -H "X-Api-Key: $KEY" https://predatarr.lan:9797/api/v1/stats/history
```

`ca.pem` is predatarr's certificate authority, from `/data/tls/`. You do not need it with a certificate your machine already trusts.

Some useful requests:

| Request | What it does |
|---|---|
| `GET /api/v1/health` | Answers `ok` while the process runs. Needs no key. |
| `GET /api/v1/ready` | 200 only when the database answers too. Needs no key. |
| `GET /api/v1/stats/history` | The numbers behind the History page |
| `GET /api/v1/backup/database` | A copy of the database |
| `GET /api/v1/backup/config` | The configuration, without secrets |
| `POST /api/v1/backup/snapshots` | Take a snapshot now |

## AI keys

An AI agent that helps you debug can read predatarr directly. Make a key under **AI keys** and give the agent the address of `/api/v1/ai`, which lists what it can read: problems, settings, sync and hunt state, indexer errors, history and logs.

```sh
curl -sS --cacert ca.pem -H "Authorization: Bearer $AI_KEY" https://predatarr.lan:9797/api/v1/ai/overview
```

The key opens nothing else and changes nothing. It never sees a stored key or password, nor what you searched for by hand or watched.

## Keys for other tools

For cross-seed, autobrr and the like, use [client keys](https://github.com/RayvenClaw/predatarr/wiki/Indexers#other-tools) instead. They open only the indexers you choose.
