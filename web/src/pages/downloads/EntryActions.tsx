import { useMutation, useQueryClient } from "@tanstack/react-query";
import { api, unwrap } from "../../api/client";
import { keys, useInstances, type QueueEntry } from "../../api/queries";
import { Button, Confirm, ErrorText, ui } from "../../components/ui";
import s from "./Downloads.module.css";

type Decision = "import" | "remove" | "leave" | "count";

/**
 * What a person can do with a download predatarr made no proposal for: import it anyway, remove
 * it, or leave it alone so it stops counting toward the hunt's queue limit. Not shown while a
 * proposal or action for the download is open (that has its own card).
 */
export function EntryActions({ e }: { e: QueueEntry }) {
  const qc = useQueryClient();
  const inst = useInstances().data?.find((i) => i.id === e.instance_id);
  const decide = useMutation({
    mutationFn: (decision: Decision) =>
      unwrap(
        api.POST("/api/v1/queue/entries/{instance}/{queue_id}/decide", {
          params: { path: { instance: e.instance_id, queue_id: e.queue_id } },
          body: { decision },
        }),
      ),
    onSettled: () => qc.invalidateQueries({ queryKey: keys.queue }),
  });
  if (e.open_action) return null;
  const finished = e.class === "import_wait";
  // Import and remove run in the instance's scan (the server answers 409 otherwise); leaving a
  // download alone does not.
  const blocked = !inst
    ? null
    : inst.settings.queue_mode === "off"
      ? `The download manager is off for ${inst.name}; turn it on to import or remove it here.`
      : !inst.enabled || inst.paused_reason
        ? `Resume or enable ${inst.name} to import or remove it here.`
        : null;
  return (
    <div className={s.buttons}>
      {finished && (
        <Confirm
          trigger={
            <Button size="sm" disabled={blocked !== null}>
              Import anyway
            </Button>
          }
          title="Import this download anyway?"
          description="predatarr asks the *arr to import every file of this download that belongs to the item it was grabbed for, whether or not it is better than the file the item has now. As with any import, the *arr replaces the current file per its own recycle bin setting."
          confirmLabel="Import"
          onConfirm={() => decide.mutateAsync("import")}
        />
      )}
      <Confirm
        trigger={
          <Button size="sm" disabled={blocked !== null}>
            Remove
          </Button>
        }
        title="Remove this download?"
        description="The download is removed from the *arr queue, with the download client's copy and a blocklist entry as set in this instance's queue settings. Library files are not touched."
        confirmLabel="Remove"
        onConfirm={() => decide.mutateAsync("remove")}
      />
      <Button
        size="sm"
        variant="ghost"
        busy={decide.isPending}
        onClick={() => decide.mutate(e.left ? "count" : "leave")}
      >
        {e.left ? "Count it again" : "Leave it"}
      </Button>
      {blocked && <span className={ui.hint}>{blocked}</span>}
      {decide.isError && <ErrorText error={decide.error} />}
    </div>
  );
}
