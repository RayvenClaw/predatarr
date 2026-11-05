import { Link } from "react-router";
import { languageName, useLanguages, useTargets, type Language } from "../../api/queries";
import {
  buttonClass,
  Card,
  Chip,
  EmptyState,
  ErrorState,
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

type Rule = { any_of?: string[] | null; all_of?: string[] | null };

/** "German / English": any of them; "German + English": all of them. */
function langList(rule: Rule, langs: Language[] | undefined) {
  const codes = rule.all_of ?? rule.any_of ?? [];
  return codes.map((c) => languageName(langs, c)).join(rule.all_of ? " + " : " / ");
}

/** The alternatives a file may pass, each as one pill, in order. */
function Accepts({ def, langs }: { def: TargetDef; langs: Language[] | undefined }) {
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

export function TargetsPage() {
  const targets = useTargets();
  const languages = useLanguages();

  return (
    <>
      <PageHeader
        title="Targets"
        help={HELP.targets}
        description="What a file must have: audio and subtitle languages, and quality."
        actions={
          <Link className={buttonClass("primary")} to="/targets/new">
            <span aria-hidden="true">+</span> New target
          </Link>
        }
      />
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
                  <div className={s.targetMain}>
                    <h2 className={s.targetName}>
                      <Link to={`/targets/${t.id}`}>{t.name}</Link>
                    </h2>
                    <Accepts def={t.definition} langs={languages.data} />
                  </div>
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
                </li>
              );
            })}
          </ul>
        </Card>
      )}
    </>
  );
}
