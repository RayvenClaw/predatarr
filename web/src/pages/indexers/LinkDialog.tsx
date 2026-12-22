import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState, type FormEvent } from "react";
import { Link } from "react-router";
import { api, unwrap } from "../../api/client";
import { useInstances, type Instance } from "../../api/queries";
import {
  Button,
  Checkbox,
  Chip,
  Confirm,
  EmptyState,
  ErrorState,
  ErrorText,
  Field,
  Loading,
  Modal,
  useDiscardQuestion,
  ui,
  cx,
} from "../../components/ui";
import { useLeaveGuard } from "../../lib/hooks";
import { indexerKeys, wholeError, type Indexer, type IndexerLink } from "./queries";
import s from "./Indexers.module.css";

/** The API takes at most this many category ids per link. */
const MAX_CATEGORIES = 64;

const DISCARD_MESSAGE = "Go back without saving? Your changes will be lost.";

/** The settings of one indexer in one instance. Saving creates the link. */
function LinkForm({
  indexer,
  inst,
  link,
  onDone,
  onDirty,
  onBusy,
}: {
  indexer: Indexer;
  inst: Instance;
  link: IndexerLink | undefined;
  onDone: () => void;
  /** Whether the form now differs from what it opened with. */
  onDirty: (dirty: boolean) => void;
  /** Whether a save or removal is running, so the dialog cannot be closed under it. */
  onBusy: (busy: boolean) => void;
}) {
  const qc = useQueryClient();
  const heading = useRef<HTMLHeadingElement>(null);
  // The Edit or Link button that opened this form is gone; start at its top instead of <body>.
  useEffect(() => heading.current?.focus(), []);
  const [enabled, setEnabled] = useState(link?.enabled ?? true);
  const [rss, setRss] = useState(link?.enable_rss ?? true);
  const [auto, setAuto] = useState(link?.enable_auto ?? true);
  const [interactive, setInteractive] = useState(link?.enable_interactive ?? true);
  const [expand, setExpand] = useState(link?.titles_expand ?? true);
  const [seeders, setSeeders] = useState(String(link?.min_seeders ?? 1));
  const [priority, setPriority] = useState(link?.priority != null ? String(link.priority) : "");
  const [cats, setCats] = useState<number[]>(link?.categories ?? []);
  const [tagText, setTagText] = useState((link?.tags ?? []).join(", "));
  const current = { enabled, rss, auto, interactive, expand, seeders, priority, cats, tagText };
  const [start] = useState(current);
  const dirty = JSON.stringify(current) !== JSON.stringify(start);
  useEffect(() => {
    onDirty(dirty);
    return () => onDirty(false);
  }, [dirty, onDirty]);
  // The dialog guards its own close; this guards leaving the page, by the description's link to
  // the Index sync page or by closing the tab.
  useLeaveGuard(dirty);
  const tags = tagText.split(/[\s,]+/).filter(Boolean);
  const tagsBad = tags.length > 10 || tags.some((t) => t.length > 32 || !/^[a-z0-9-]+$/.test(t));

  const options = (indexer.caps?.categories ?? []).flatMap((c) => [
    { id: c.id, name: c.name },
    ...c.subs.map((x) => ({ id: x.id, name: `${c.name} / ${x.name}` })),
  ]);
  const seedersN = Number(seeders);
  const priorityN = priority.trim() === "" ? null : Number(priority);
  const seedersError = indexer.protocol === "torrent" ? wholeError(seeders, 0, 1000) : undefined;
  const priorityError = priorityN === null ? undefined : wholeError(priority, 1, 50);
  const catsError =
    cats.length > MAX_CATEGORIES
      ? `Tick at most ${MAX_CATEGORIES} categories; ${cats.length} are ticked.`
      : undefined;

  const save = useMutation({
    mutationFn: () =>
      unwrap(
        api.PUT("/api/v1/instances/{id}/indexers/{indexer_id}", {
          params: { path: { id: inst.id, indexer_id: indexer.id } },
          body: {
            enabled,
            categories: cats,
            enable_rss: rss,
            enable_auto: auto,
            enable_interactive: interactive,
            titles_expand: expand,
            min_seeders: seedersN,
            tags,
            ...(priorityN !== null ? { priority: priorityN } : {}),
          },
        }),
      ),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: indexerKeys.all });
      onDone();
    },
  });
  const unlink = useMutation({
    mutationFn: () =>
      unwrap(
        api.DELETE("/api/v1/instances/{id}/indexers/{indexer_id}", {
          params: { path: { id: inst.id, indexer_id: indexer.id } },
        }),
      ),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: indexerKeys.all });
      onDone();
    },
  });
  const busy = save.isPending || unlink.isPending;
  useEffect(() => {
    onBusy(busy);
    return () => onBusy(false);
  }, [busy, onBusy]);
  function submit(e: FormEvent) {
    e.preventDefault();
    if (!seedersError && !priorityError && !tagsBad && !catsError) save.mutate();
  }
  const discard = useDiscardQuestion(DISCARD_MESSAGE);
  /** Leaves without saving, as the dialog's ✕ does: unsaved changes are asked about first. */
  function back() {
    if (dirty) discard.ask(onDone);
    else onDone();
  }

  return (
    <form className={s.form} onSubmit={submit} noValidate>
      {discard.question}
      <h3 ref={heading} tabIndex={-1} className={cx(ui.cardTitle, ui.flush)}>
        {inst.name}
      </h3>
      <Checkbox
        label={`Use ${indexer.name} in ${inst.name}`}
        checked={enabled}
        onChange={setEnabled}
      />
      <fieldset className={ui.fieldset}>
        <legend>Searches</legend>
        <Checkbox label="RSS sync" checked={rss} onChange={setRss} />
        <Checkbox label="Automatic search" checked={auto} onChange={setAuto} />
        <Checkbox label="Interactive search" checked={interactive} onChange={setInteractive} />
        <Checkbox
          label="Language title searches"
          checked={expand}
          onChange={setExpand}
          hint="If the instance searches by language titles too. Off saves this indexer's queries; what it finds is still renamed."
        />
      </fieldset>
      <div className={s.two}>
        {indexer.protocol === "torrent" && (
          <Field label="Minimum seeders" error={seedersError}>
            {(p) => (
              <input
                {...p}
                className={ui.input}
                type="number"
                min={0}
                max={1000}
                value={seeders}
                onChange={(e) => setSeeders(e.target.value)}
              />
            )}
          </Field>
        )}
        <Field
          label="Priority in this instance"
          hint="Counts toward the shared entry's priority. Empty: the indexer's own priority."
          error={priorityError}
        >
          {(p) => (
            <input
              {...p}
              className={ui.input}
              type="number"
              min={1}
              max={50}
              value={priority}
              onChange={(e) => setPriority(e.target.value)}
            />
          )}
        </Field>
      </div>
      <Field
        label="Tags"
        hint="Put these tags on the entry in the instance (created there if missing). Lowercase letters, digits and hyphens, separated by commas. The shared entry carries them only if every linked indexer of this protocol has tags, and at Add and remove only when it is created. Empty leaves the entry's own tags alone."
        error={tagsBad ? "Up to 10 tags of lowercase letters, digits and hyphens." : undefined}
      >
        {(p) => (
          <input
            {...p}
            className={ui.input}
            autoComplete="off"
            spellCheck={false}
            autoCapitalize="none"
            value={tagText}
            onChange={(e) => setTagText(e.target.value)}
          />
        )}
      </Field>
      <fieldset className={ui.fieldset}>
        <legend>Categories</legend>
        {options.length === 0 ? (
          <p className={ui.hint}>
            Test the indexer first to learn its categories. Until then all categories are allowed.
          </p>
        ) : (
          <>
            <p className={ui.hint}>
              Nothing ticked means every category of the indexer.{" "}
              {inst.kind === "radarr" ? "Radarr uses the 2000s." : "Sonarr uses the 5000s."}
            </p>
            <div className={s.cats}>
              {options.map((o) => (
                <Checkbox
                  key={o.id}
                  label={`${o.id} ${o.name}`}
                  checked={cats.includes(o.id)}
                  onChange={(v) => setCats((c) => (v ? [...c, o.id] : c.filter((x) => x !== o.id)))}
                />
              ))}
            </div>
          </>
        )}
        {catsError && <p className={ui.errorText}>{catsError}</p>}
      </fieldset>
      <ErrorText error={save.error} />
      <div className={ui.actions}>
        <Button onClick={back} disabled={busy}>
          Back
        </Button>
        <Button type="submit" variant="primary" busy={save.isPending}>
          Save
        </Button>
        {link && (
          <Confirm
            trigger={<Button variant="danger">Remove from {inst.name}</Button>}
            title={`Remove ${indexer.name} from ${inst.name}?`}
            description={`Its settings for ${inst.name} are lost, and predatarr stops asking it for ${inst.name}. The shared entry stays while another indexer of this protocol is linked.`}
            confirmLabel="Remove"
            onConfirm={() => unlink.mutateAsync()}
          />
        )}
      </div>
    </form>
  );
}

/** Which instances use an indexer, and how. */
export function LinkDialog({
  indexer,
  open,
  onOpenChange,
}: {
  indexer: Indexer;
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  const instances = useInstances();
  const [pick, setPick] = useState<number | null>(null);
  const inst = instances.data?.find((i) => i.id === pick);
  const [formDirty, setFormDirty] = useState(false);
  const [formBusy, setFormBusy] = useState(false);
  // Back in the list (Back, Save or Remove), focus returns to the row the form was opened from.
  const rowButtons = useRef(new Map<number, HTMLButtonElement>());
  const returnTo = useRef<number | null>(null);
  useEffect(() => {
    if (pick !== null || returnTo.current === null) return;
    rowButtons.current.get(returnTo.current)?.focus();
    returnTo.current = null;
  }, [pick]);

  return (
    <Modal
      open={open}
      onOpenChange={onOpenChange}
      title={`Instances using ${indexer.name}`}
      dirty={!!inst && formDirty}
      busy={!!inst && formBusy}
      description={
        <>
          An instance can only use an indexer it is linked to. Use the{" "}
          <Link to="/indexers/sync">Index sync page</Link> to put linked indexers into the instance.
        </>
      }
      wide
    >
      {instances.isPending && <Loading />}
      {instances.isError && !instances.data && (
        <ErrorState error={instances.error} onRetry={() => void instances.refetch()} />
      )}
      {instances.data?.length === 0 && (
        <EmptyState title="No instances yet">Add a Radarr or Sonarr instance first.</EmptyState>
      )}
      {instances.data && !inst && (
        <ul className={cx(ui.list, ui.divided)}>
          {instances.data.map((i) => {
            const link = indexer.links.find((l) => l.instance_id === i.id);
            return (
              <li key={i.id} className={ui.row}>
                <span className={ui.rowMain}>
                  <span className={ui.rowTitle}>{i.name}</span>
                  <span className={ui.rowMeta}>
                    <Chip tone="outline">{i.kind === "radarr" ? "Radarr" : "Sonarr"}</Chip>
                    {link ? (
                      <Chip tone={link.enabled ? "ok" : "neutral"} icon={link.enabled ? "✓" : "–"}>
                        {link.enabled ? "Linked" : "Linked, off"}
                      </Chip>
                    ) : (
                      <Chip tone="neutral">Not linked</Chip>
                    )}
                  </span>
                </span>
                <Button
                  ref={(el) => {
                    if (el) rowButtons.current.set(i.id, el);
                    else rowButtons.current.delete(i.id);
                  }}
                  onClick={() => {
                    returnTo.current = i.id;
                    setPick(i.id);
                  }}
                  aria-label={`${link ? "Edit" : "Link"} ${i.name}`}
                >
                  {link ? "Edit" : "Link"}
                </Button>
              </li>
            );
          })}
        </ul>
      )}
      {inst && (
        <LinkForm
          indexer={indexer}
          inst={inst}
          link={indexer.links.find((l) => l.instance_id === inst.id)}
          onDone={() => setPick(null)}
          onDirty={setFormDirty}
          onBusy={setFormBusy}
        />
      )}
    </Modal>
  );
}
