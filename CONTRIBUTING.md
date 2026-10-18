# Contributing

Everything is built and tested in containers: the host needs only Docker.

## Changes

- One logical change per commit, with an imperative subject of at most 72 characters. The body says
  why, and what was rejected.
- Every feature leaves a test, and the test passes in a container.
- No secret, token, host name or library title in a tracked file, a test, a log line or a commit
  message.

## Security checklist

Every change keeps to this list:

- **Input**: validate type, length and range at every trust boundary — HTTP, CLI args, env, files, external API responses. Reject on failure.
- **Injection**: parameterised SQL; subprocesses with an argv array, never a shell string; no `eval` of external data.
- **Secrets**: loaded at runtime from env or mounted secret files. Absent from code, images, git, logs and error messages; `.env` stays in `.gitignore`.
- **Auth**: deny by default; authenticate and authorise every endpoint; compare secrets in constant time.
- **Transport**: TLS for anything leaving the host, with certificate verification on.
- **Errors**: users see a generic message; details go to logs, scrubbed of secrets.
- **Containers**: non-root `USER`, `--read-only`, `--cap-drop ALL`, `--security-opt no-new-privileges`, ports bound to `127.0.0.1` unless meant to be public.
- **Supply chain**: base images pinned by tag and digest; dependencies pinned through a committed lockfile; no `latest`.

## License

predatarr is licensed under the [GNU General Public License v3.0](LICENSE) (`GPL-3.0-only`).
By contributing you agree that your contribution is published under the same license.
