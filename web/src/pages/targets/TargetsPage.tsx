import { lazy, Suspense, useState } from "react";
import { Link } from "react-router";
import { languageName, useLanguages, useTargets, type Language } from "../../api/queries";
import {
  Button,
  buttonClass,
  Card,
  Chip,
  EmptyState,
  ErrorState,
  ErrorText,
  PageHeader,
  RelTime,
  Skeleton,
  Skeletons,
  ui,
} from "../../components/ui";
import type { TargetDef } from "./model";
import { UsedBy } from "./UsedBy";
import s from "./Targets.module.css";
import { HELP } from "../../app/help";
import { exportTargets, MAX_IN_FILE } from "./presets";

const PresetImport = lazy(() =>
  import("./PresetImport").then((m) => ({ default: m.PresetImport })),
);

type Rule = { any_of?: string[] | null; all_of?: string[] | null };

/** "German / English": any of them; "German + English": all of them. */
function langList(rule: Rule, langs: Language[] | undefined) {
  const codes = rule.all_of ?? rule.any_of ?? [];
  return codes.map((c) => languageName(langs, c)).join(rule.all_of ? " + " : " / ");
}

/** The alternatives a file may pass, each as one pill, in order. */
function Accepts({ def, langs }: { def: TargetDef; langs: Language[] | undefined }) {
  if (def.accept.length === 0) return <p className={s.accepts}>Any language</p>;
  return (
    <ol className={s.accepts} aria-label="Accepts">
      {def.accept.map((a, i) => (
        <li key={i}>
          {i > 0 && <span className={s.or}>or </span>}
          <span className={s.accept}>
            {a.audio && (
              <span>
                <span className={s.acceptKind}>Audio</span> {langList(a.audio, langs)}
              </span>
            )}
            {a.audio && a.subtitles && " "}
            {a.subtitles && (
              <span>
                <span className={s.acceptKind}>Subtitles</span> {langList(a.subtitles, langs)}
              </span>
            )}
          </span>
        </li>
      ))}
    </ol>
  );
}

/** The target-wide settings that differ from passing on languages alone. */
function qualityNotes(def: TargetDef): string[] {
  const notes: string[] = [];
  if (def.quality?.min_resolution) notes.push(`≥ ${def.quality.min_resolution}p`);
  if (def.quality?.use_arr_cutoff) notes.push("*arr cutoff");
  const until = def.upgrade_until;
  if (until)
    notes.push(until === 1 ? "hunts until alternative 1" : `hunts until alternatives 1–${until}`);
  return notes;
}

/** Saves a preset file of the targets (all when `ids` is empty); a failure is shown beside. */
function ExportButton({
  ids,
  name,
  label,
  size,
}: {
  ids: number[];
  name?: string;
  label: string;
  size?: "sm";
}) {
  const [state, setState] = useState<{ busy: boolean; error?: unknown }>({ busy: false });
  return (
    <>
      <Button
        size={size}
        busy={state.busy}
        onClick={() => {
          setState({ busy: true });
          exportTargets(ids, name).then(
            () => setState({ busy: false }),
            (error: unknown) => setState({ busy: false, error }),
          );
        }}
      >
        {label}
      </Button>
      {state.error !== undefined && <ErrorText error={state.error} />}
    </>
  );
}

export function TargetsPage() {
  const targets = useTargets();
  const languages = useLanguages();
  const [importing, setImporting] = useState(false);

  return (
    <>
      <PageHeader
        title="Targets"
        help={HELP.targets}
        description="What a file must have: audio and subtitle languages, and quality."
        actions={
          <>
            <Button onClick={() => setImporting(true)}>Import preset</Button>
            {targets.data && targets.data.length > 0 && targets.data.length <= MAX_IN_FILE && (
              <ExportButton ids={[]} label="Export all" />
            )}
            <Link className={buttonClass("primary")} to="/targets/new">
              <span aria-hidden="true">+</span> New target
            </Link>
          </>
        }
      />
      {importing && (
        <Suspense fallback={null}>
          <PresetImport onClose={() => setImporting(false)} />
        </Suspense>
      )}
      {targets.isPending && (
        <Skeletons className={ui.list}>
          <Skeleton height="3rem" />
          <Skeleton height="3rem" />
        </Skeletons>
      )}
      {/* A failed refresh keeps the list; only a first load that failed has nothing to show. */}
      {targets.isError && !targets.data && (
        <ErrorState error={targets.error} onRetry={() => void targets.refetch()} />
      )}
      {targets.data?.length === 0 && (
        <Card>
          <EmptyState
            title="No targets yet"
            action={
              <Link className={buttonClass("primary")} to="/targets/new">
                <span aria-hidden="true">+</span> New target
              </Link>
            }
          >
            Start from the “English household” example and adjust it.
          </EmptyState>
        </Card>
      )}
      {targets.data && targets.data.length > 0 && (
        <Card className={s.targetCard}>
          <ul className={s.targets}>
            {targets.data.map((t) => {
              const notes = qualityNotes(t.definition);
              return (
                <li key={t.id} className={s.target}>
                  <h2 className={s.targetName}>
                    <Link to={`/targets/${t.id}`}>{t.name}</Link>
                  </h2>
                  <Accepts def={t.definition} langs={languages.data} />
                  <div className={s.targetMeta}>
                    {notes.length > 0 && <span>{notes.join(" · ")}</span>}
                    {t.used_by.length > 0 ? (
                      <span>
                        Used by <UsedBy ids={t.used_by} /> ·{" "}
                        <Link to={`/findings?target=${t.id}`}>Show its findings</Link>
                      </span>
                    ) : (
                      <Chip tone="outline">Unused</Chip>
                    )}
                    <span>
                      Updated <RelTime at={t.updated_at} />
                    </span>
                  </div>
                  <div className={s.targetAction}>
                    <ExportButton ids={[t.id]} name={t.name} label="Export" size="sm" />
                  </div>
                </li>
              );
            })}
          </ul>
        </Card>
      )}
    </>
  );
}
