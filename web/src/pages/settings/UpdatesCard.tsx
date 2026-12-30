import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { api, unwrap } from "../../api/client";
import { NewsWindow } from "../../app/News";
import { UPDATES, useUpdates } from "../../app/updates";
import { Switch } from "../../components/Switch";
import {
  Alert,
  Button,
  Card,
  ErrorState,
  ErrorText,
  Loading,
  RelTime,
  ui,
} from "../../components/ui";
import { AUDIT } from "./queries";
import s from "./Settings.module.css";

const WHY: Record<string, string> = {
  unreachable: "GitHub could not be reached",
  rate_limited: "GitHub takes no more questions from this address for now",
  unexpected_answer: "GitHub answered something else than a list of versions",
};

/** The daily look for a new version, off until switched on, and what this version brought. */
export function UpdatesCard() {
  const qc = useQueryClient();
  const updates = useUpdates();
  const [open, setOpen] = useState(false);
  const check = useMutation({
    mutationFn: () => unwrap(api.POST("/api/v1/system/updates/check")),
    onSuccess: (d) => {
      qc.setQueryData(UPDATES, d);
      void qc.invalidateQueries({ queryKey: ["system", "status"] });
    },
  });
  const set = useMutation({
    mutationFn: (enabled: boolean) =>
      unwrap(api.PUT("/api/v1/system/updates", { body: { enabled } })),
    onSuccess: (d) => {
      qc.setQueryData(UPDATES, d);
      void qc.invalidateQueries({ queryKey: AUDIT });
      void qc.invalidateQueries({ queryKey: ["system", "status"] });
      // Whoever switches it on wants to know now, not at the next round.
      if (d.enabled) check.mutate();
    },
  });
  const d = updates.data;
  return (
    <Card aria-labelledby="updates-title">
      <h2 id="updates-title" className={ui.cardTitle}>
        Updates
      </h2>
      {updates.isPending && <Loading />}
      {updates.isError && (
        <ErrorState
          stale={!!d}
          title="Could not load the check for updates"
          error={updates.error}
          onRetry={() => void updates.refetch()}
        />
      )}
      {d && (
        <div className={s.form}>
          {d.available && (
            <Alert tone="info" icon="↑">
              <span>
                <strong>Version {d.available} is available.</strong> This is {d.current}.
              </span>
              <Button size="sm" onClick={() => setOpen(true)}>
                See what it brings
              </Button>
            </Alert>
          )}
          <Switch
            label="Check for new versions"
            hint="Asks GitHub once a day which versions are out. GitHub sees this server's internet address and the version that asks, nothing else. predatarr never updates itself."
            checked={set.isPending ? set.variables : d.enabled}
            disabled={set.isPending}
            onChange={(on) => set.mutate(on)}
          />
          <div className={ui.actions}>
            <Button busy={check.isPending} onClick={() => check.mutate()}>
              Check now
            </Button>
            <Button onClick={() => setOpen(true)}>What's new</Button>
          </div>
          <p className={ui.hint} role="status">
            {d.last_error ? (
              <>
                The check <RelTime at={d.last_run_at} /> failed:{" "}
                {WHY[d.last_error] ?? "see the log"}.
              </>
            ) : (
              d.last_ok_at != null && (
                <>
                  Checked <RelTime at={d.last_ok_at} />
                  {!d.released
                    ? ". This build is no release, so it cannot tell whether one is newer."
                    : d.available
                      ? "."
                      : ". You have the newest version."}
                </>
              )
            )}
          </p>
          <ErrorText error={set.error ?? check.error} />
        </div>
      )}
      <NewsWindow open={open} onClose={() => setOpen(false)} />
    </Card>
  );
}
