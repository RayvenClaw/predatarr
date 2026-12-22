/**
 * Sending a release on (docs/specs/nzb-library.md, "Sending a release on"): to a download client, or
 * pushed to Sonarr or Radarr. The caller supplies the request, since a library entry and a search result
 * name the release differently. A push is the one thing here that skips "the *arr chooses", so the
 * dialog says so and shows the *arr's own answer.
 */
import { useMutation } from "@tanstack/react-query";
import { useState } from "react";
import { Alert, Button, ErrorText, Field, Modal, Select, ui } from "../../components/ui";
import { type Schemas } from "../../api/client";
import { type SendTargets } from "./sendTargets";
import s from "./NzbLibrary.module.css";

type Target = Schemas["SendTarget"];
type Result = Schemas["SendResult"];

/** `c3` / `a7`: what the select holds. */
const code = (kind: "c" | "a", id: number) => `${kind}${id}`;

export function SendDialog({
  title,
  targets,
  send,
  onClose,
}: {
  title: string;
  targets: SendTargets;
  send: (target: Target) => Promise<Result>;
  onClose: () => void;
}) {
  const first = targets.clients[0]
    ? code("c", targets.clients[0].id)
    : targets.arrs[0]
      ? code("a", targets.arrs[0].id)
      : "";
  const [choice, setChoice] = useState(first);
  const [origin, setOrigin] = useState(targets.origin ?? "");
  const toArr = choice.startsWith("a");
  const id = Number(choice.slice(1));
  const run = useMutation({
    mutationFn: () =>
      send(
        toArr
          ? {
              kind: "arr",
              id,
              origin: origin.trim() && origin !== targets.origin ? origin.trim() : null,
            }
          : { kind: "client", id },
      ),
  });
  const result = run.data;
  // An *arr that answered but refused the release has not taken it: the dialog stays open for
  // another try or another target.
  const done = !!result?.ok && result.approved !== false;
  return (
    <Modal
      open
      onOpenChange={(open) => !open && onClose()}
      title={title}
      busy={run.isPending}
      footer={
        <>
          <Button disabled={run.isPending} onClick={onClose}>
            {result ? "Close" : "Cancel"}
          </Button>
          {!done && (
            <Button
              variant="primary"
              busy={run.isPending}
              disabled={!choice || (toArr && !origin.trim())}
              onClick={() => run.mutate()}
            >
              Send
            </Button>
          )}
        </>
      }
    >
      <Field label="Send to">
        {(p) => (
          <Select
            {...p}
            value={choice}
            disabled={run.isPending || done}
            onChange={(e) => {
              setChoice(e.target.value);
              run.reset();
            }}
          >
            {targets.clients.map((c) => (
              <option key={`c${c.id}`} value={code("c", c.id)}>
                {c.name} ({c.kind === "nzbget" ? "NZBGet" : "SABnzbd"})
              </option>
            ))}
            {targets.arrs.map((a) => (
              <option key={`a${a.id}`} value={code("a", a.id)}>
                {a.name} ({a.kind === "sonarr" ? "Sonarr" : "Radarr"}, release push)
              </option>
            ))}
          </Select>
        )}
      </Field>
      {toArr && (
        <>
          <p className={ui.hint}>
            This skips the *arr&apos;s own search: you pick the release. The *arr still checks it
            against its profile and refuses what it would not take, and says why below. The NZB is
            kept in your library first, and the *arr fetches it from the address below.
          </p>
          <Field
            label="Address the *arr reaches predatarr at"
            hint="Set PREDATARR_PUBLIC_ORIGIN to make this the default."
          >
            {(p) => (
              <input
                {...p}
                className={ui.input}
                spellCheck={false}
                autoCapitalize="none"
                value={origin}
                disabled={run.isPending || done}
                onChange={(e) => setOrigin(e.target.value)}
              />
            )}
          </Field>
        </>
      )}
      {result && (
        <div className={s.sendResult}>
          <Alert
            role="status"
            tone={done ? "ok" : result.ok ? "warn" : "danger"}
            icon={done ? "✓" : result.ok ? "!" : "✕"}
          >
            <p>{result.message}</p>
            {result.rejections.length > 0 && (
              <ul>
                {result.rejections.map((r) => (
                  <li key={r}>{r}</li>
                ))}
              </ul>
            )}
          </Alert>
        </div>
      )}
      <ErrorText error={run.error} />
    </Modal>
  );
}
