import { useQuery, useQueryClient } from "@tanstack/react-query";
import { api, unwrap, type Schemas } from "../../api/client";
import { REPOSITORY, UPDATES } from "../../app/updates";
import { Button, buttonClass, ErrorState, Loading, Modal, ui } from "../../components/ui";
import { formatCalendarDate } from "../../lib/format";
import { Markdown } from "./Markdown";
import s from "./WhatsNew.module.css";

type Release = Schemas["VersionNotes"];

function Notes({ release, title }: { release: Release; title: string }) {
  const day = release.date ? Date.parse(release.date) / 1000 : null;
  return (
    <section className={s.release} aria-label={title}>
      <div className={s.head}>
        <h3>{title}</h3>
        {day !== null && <span className={ui.hint}>{formatCalendarDate(day)}</span>}
      </div>
      {release.notes ? (
        <Markdown text={release.notes} base={`${REPOSITORY}/blob/v${release.version}/`} />
      ) : (
        <p className={ui.hint}>
          Its notes are on{" "}
          <a href={release.url} target="_blank" rel="noopener noreferrer">
            GitHub
          </a>
          .
        </p>
      )}
    </section>
  );
}

/** What a newer version brings, if one is out, and what the installed one changed. */
export function WhatsNew({ updated = false, onClose }: { updated?: boolean; onClose: () => void }) {
  const qc = useQueryClient();
  const notes = useQuery({
    queryKey: [...UPDATES, "notes"],
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/system/updates/notes", { signal })),
    // What it lists depends on what was seen, so not from an earlier opening.
    gcTime: 0,
  });
  const { available = [], installed = [] } = notes.data ?? {};
  const close = () => {
    onClose();
    if (installed.length === 0) return;
    // Seen: not before it is closed, or leaving the page halfway would count.
    qc.setQueryData<Schemas["Updates"]>(UPDATES, (u) => u && { ...u, unseen: false });
    // It opens once more on the next visit when this fails, which is no harm.
    void unwrap(api.POST("/api/v1/system/updates/seen")).catch(() => {});
  };
  const newest = available[0];
  const current = installed[0];
  return (
    <Modal
      open
      onOpenChange={close}
      wide
      title={updated && current ? `predatarr was updated to ${current.version}` : "What's new"}
      footer={
        <>
          <a
            className={buttonClass("ghost")}
            href={`${REPOSITORY}/blob/main/CHANGELOG.md`}
            target="_blank"
            rel="noopener noreferrer"
          >
            All versions
          </a>
          {newest && (
            <a
              className={buttonClass()}
              href={`${REPOSITORY}/blob/v${newest.version}/docs/upgrading.md`}
              target="_blank"
              rel="noopener noreferrer"
            >
              How to update
            </a>
          )}
          <Button variant="primary" onClick={close}>
            Close
          </Button>
        </>
      }
    >
      {notes.isPending && <Loading />}
      {notes.isError && (
        <ErrorState
          title="Could not load what is new"
          error={notes.error}
          onRetry={() => void notes.refetch()}
        />
      )}
      {notes.data && (
        // Longer than the window, so it takes focus: the arrow keys scroll it.
        <div className={s.notes} tabIndex={0} role="region" aria-label="Changes">
          {available.map((r) => (
            <Notes key={r.version} release={r} title={`Version ${r.version} is available`} />
          ))}
          {installed.map((r, i) => (
            <Notes
              key={r.version}
              release={r}
              title={
                i === 0 && !updated ? `Version ${r.version}, installed` : `Version ${r.version}`
              }
            />
          ))}
        </div>
      )}
    </Modal>
  );
}
