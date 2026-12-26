import { useMutation, useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { api, unwrap, type Schemas } from "../../api/client";
import {
  Button,
  Chip,
  EmptyState,
  ErrorState,
  ErrorText,
  Field,
  Loading,
  Select,
  Table,
  cx,
  ui,
} from "../../components/ui";
import { formatBytes, formatCount, plural } from "../../lib/format";
import { LANGUAGES_UNKNOWN, QUALITY_UNREAD } from "./filterReasons";
import s from "./Indexers.module.css";
import { ruleText, useIndexers } from "./queries";

type Explanation = Schemas["Explanation"];
type ProfileAnswer = Schemas["ProfileAnswer"];
type ReleaseProfileAnswer = Schemas["ReleaseProfileAnswer"];

const GIB = 1024 ** 3;
/** The API's limit on a title, in bytes. */
const TITLE_MAX = 512;
const QUERY_MAX = 2048;
/** The server counts UTF-8 bytes, not the UTF-16 units `maxLength` counts. */
const bytesOf = (text: string) => new TextEncoder().encode(text).length;
const tooLong = (text: string, max: number) =>
  bytesOf(text) > max
    ? `At most ${formatCount(max)} bytes; this has ${formatCount(bytesOf(text))}.`
    : undefined;

const PLACEMENT: Record<ProfileAnswer["quality"], string> = {
  allowed: "Allowed",
  not_allowed: "Not allowed",
  not_listed: "Not listed",
  unknown: "Could not tell",
};

const DOUBT: Record<string, string> = {
  quality_unparsed: "the quality in the name could not be read",
  quality_not_listed: "the quality is not in the profile",
  score: "the score depends on a format that could not be decided",
  upgrade_release_quality: "whether the quality is an upgrade",
  upgrade_file_quality: "the quality of the file on disk",
  upgrade_revision: "the revision of the file on disk",
  upgrade_score: "whether the score is an upgrade",
  size_runtime: "the size, as the length of the item is not known",
  size_quality_not_listed: "the size, as the instance lists none for the quality",
  release_profile_indexer: "a release profile for one indexer, as the one asking is not known",
  release_profile_word: "a word of a release profile that could not be decided",
};

function verdictChip(e: Explanation, recording: boolean) {
  if (e.verdict === "remove") {
    return <Chip tone="danger">{recording ? "Would be removed" : "Removed"}</Chip>;
  }
  return e.verdict === "keep_unsure" ? (
    <Chip tone="warn">Kept, not sure</Chip>
  ) : (
    <Chip tone="ok">Kept</Chip>
  );
}

function score(p: ProfileAnswer) {
  if (p.score_low === p.score_high) return formatCount(p.score_low);
  return `${formatCount(p.score_low)} to ${formatCount(p.score_high)}`;
}

function answerText(p: ProfileAnswer) {
  if (p.rule) return ruleText(p.rule);
  if (!p.unsure) return "Passes";
  return `Not sure: ${p.doubts.map((d) => DOUBT[d] ?? d).join(", ")}`;
}

/** The formats this profile scores that matched, or that could not be decided. */
function FormatList({ p }: { p: ProfileAnswer }) {
  const shown = p.formats.filter((f) => f.matched !== "fail");
  if (shown.length === 0) return null;
  return (
    <ul className={s.formats} aria-label={`Formats of ${p.name}`}>
      {shown.map((f) => (
        <li key={f.id}>
          {f.name} ({f.score > 0 ? "+" : ""}
          {formatCount(f.score)}){f.matched === "unknown" && ", could not tell"}
        </li>
      ))}
    </ul>
  );
}

/** `why` is missing for languages no custom format asks for. */
const notSure = (reasons: Record<string, string>, why: string | null | undefined) =>
  why ? `Not sure. ${reasons[why] ?? why}.` : "Not looked at: no custom format needs them.";

/** The sizes the instance takes, like "1.0 GiB to 5.0 GiB for 97 minutes". */
function sizeText({ min, max, minutes_low: low, minutes_high: high }: Schemas["SizeAnswer"]) {
  const range =
    min != null && max != null
      ? `${formatBytes(min)} to ${formatBytes(max)}`
      : min != null
        ? `At least ${formatBytes(min)}`
        : `At most ${formatBytes(max ?? 0)}`;
  return `${range} for ${low === high ? plural(low, "minute") : `${formatCount(low)} to ${plural(high, "minute")}`}`;
}

function wordsText(w: ReleaseProfileAnswer) {
  if (w.ignored.length > 0) return `holds ${w.ignored.join(", ")}`;
  if (w.has_required === "fail") return `holds none of ${w.required.join(", ")}`;
  return w.refuses === "unknown" ? "could not tell" : "takes it";
}

function Result({ e, recording }: { e: Explanation; recording: boolean }) {
  return (
    <div className={s.stack} role="status">
      <p className={cx(ui.flush, s.verdict)}>
        {verdictChip(e, recording || e.recorded)} {e.rule && ruleText(e.rule)}
      </p>
      {e.recorded && (
        <p className={cx(ui.hint, ui.flush)}>
          Judged by the library item it names. This instance only records that for RSS, so the
          release stays.
        </p>
      )}
      <dl className={s.factList}>
        <dt>Quality</dt>
        <dd>{e.quality ?? notSure(QUALITY_UNREAD, e.quality_unparsed)}</dd>
        {e.group && (
          <>
            <dt>Group</dt>
            <dd>{e.group}</dd>
          </>
        )}
        <dt>Languages</dt>
        <dd>{e.languages?.join(", ") || notSure(LANGUAGES_UNKNOWN, e.languages_unknown)}</dd>
        {e.item && (
          <>
            <dt>Library item</dt>
            <dd>{e.item}</dd>
          </>
        )}
        {e.file && (
          <>
            <dt>File on disk</dt>
            <dd>
              {e.file.quality}, score {formatCount(e.file.cf_score)}
            </dd>
          </>
        )}
        {e.size_limit && (
          <>
            <dt>Sizes taken</dt>
            <dd>{sizeText(e.size_limit)}</dd>
          </>
        )}
        {e.size_maximum != null && (
          <>
            <dt>Largest release taken</dt>
            <dd>{formatBytes(e.size_maximum)}</dd>
          </>
        )}
        {e.release_profiles.length > 0 && (
          <>
            <dt>Release profiles</dt>
            <dd>
              <ul className={s.formats} aria-label="Answer of each release profile">
                {e.release_profiles.map((w) => (
                  <li key={w.id}>
                    {w.name || `#${w.id}`}: {wordsText(w)}
                  </li>
                ))}
              </ul>
            </dd>
          </>
        )}
      </dl>
      {e.profiles.length > 0 && (
        <Table aria-label="Answer of each quality profile">
          <thead>
            <tr>
              <th scope="col">Profile</th>
              <th scope="col">Quality</th>
              <th scope="col" className={ui.num}>
                Score
              </th>
              <th scope="col">Answer</th>
            </tr>
          </thead>
          <tbody>
            {e.profiles.map((p) => (
              <tr key={p.id}>
                <td>{p.name}</td>
                <td>{PLACEMENT[p.quality]}</td>
                <td className={ui.num}>{score(p)}</td>
                <td className={ui.cellLong}>
                  {answerText(p)}
                  <FormatList p={p} />
                </td>
              </tr>
            ))}
          </tbody>
        </Table>
      )}
    </div>
  );
}

/** Judges one release name as the proxy would (docs/specs/release-filter.md §8). */
export function FilterTester({ id, recording }: { id: number; recording: boolean }) {
  const indexers = useIndexers();
  const [title, setTitle] = useState("");
  const [size, setSize] = useState("");
  const [indexer, setIndexer] = useState("");
  const [query, setQuery] = useState("");
  const bytes = Math.round(Number(size) * GIB);
  // A safe integer, or the number would leave the URL as 1e+30, which no u64 reads.
  const sizeBad = size.trim() !== "" && !(Number.isSafeInteger(bytes) && bytes >= 0);
  const titleError = tooLong(title.trim(), TITLE_MAX);
  const queryError = tooLong(query.trim(), QUERY_MAX);
  const check = useMutation({
    mutationFn: () =>
      unwrap(
        api.GET("/api/v1/instances/{id}/release-filter/explain", {
          params: {
            path: { id },
            query: {
              title: title.trim(),
              ...(size.trim() ? { size: bytes } : {}),
              ...(indexer ? { indexer: Number(indexer) } : {}),
              ...(query.trim() ? { query: query.trim() } : {}),
            },
          },
        }),
      ),
  });
  return (
    <section className={s.stack} aria-label="Try a release">
      <h3 className={cx(ui.cardTitle, ui.flush)}>Try a release</h3>
      <form
        className={s.stack}
        onSubmit={(e) => {
          e.preventDefault();
          if (title.trim() && !sizeBad && !titleError && !queryError) check.mutate();
        }}
      >
        <Field label="Release name" error={titleError}>
          {(p) => (
            <input
              {...p}
              className={ui.input}
              value={title}
              maxLength={TITLE_MAX}
              autoComplete="off"
              onChange={(e) => setTitle(e.target.value)}
            />
          )}
        </Field>
        <div className={s.two}>
          <Field label="Size in GiB" hint="Optional." error={sizeBad ? "Enter a size." : undefined}>
            {(p) => (
              <input
                {...p}
                className={ui.input}
                inputMode="decimal"
                value={size}
                onChange={(e) => setSize(e.target.value)}
              />
            )}
          </Field>
          <Field label="Indexer" hint="Its protocol and language setting count.">
            {(p) => (
              <Select {...p} value={indexer} onChange={(e) => setIndexer(e.target.value)}>
                <option value="">None in particular</option>
                {indexers.data?.map((i) => (
                  <option key={i.id} value={i.id}>
                    {i.name}
                  </option>
                ))}
              </Select>
            )}
          </Field>
        </div>
        <Field
          label="Search"
          hint="Optional: the query as the request log shows it, like t=tvsearch&tvdbid=1&season=1&ep=2. Empty judges it as an RSS release."
          error={queryError}
        >
          {(p) => (
            <input
              {...p}
              className={ui.input}
              value={query}
              maxLength={QUERY_MAX}
              autoComplete="off"
              onChange={(e) => setQuery(e.target.value)}
            />
          )}
        </Field>
        <div className={ui.actions}>
          <Button type="submit" busy={check.isPending} disabled={!title.trim()}>
            Judge it
          </Button>
        </div>
      </form>
      <ErrorText error={check.error} />
      {check.data && <Result e={check.data} recording={recording} />}
    </section>
  );
}

interface RuleProfile {
  id: number;
  name: string;
  upgradeAllowed: boolean;
  minFormatScore: number;
  cutoffFormatScore: number;
  formatItems: { format: number; score: number }[];
}

interface RuleFormat {
  id: number;
  name: string;
  specifications: unknown[];
}

/** As kept in the cache; a part that could not be read from the instance is null. */
interface Limits {
  sizes: { min: number | null; max: number | null }[] | null;
  maximum_size: number | null;
  release_profiles: { id: number; name: string }[] | null;
}

function limitsText({ sizes, maximum_size: maximum, release_profiles: words }: Limits) {
  const limited = sizes?.filter((q) => q.min || q.max).length;
  return [
    limited == null
      ? "Size limits not read yet."
      : `Size limits for ${limited === 1 ? "1 quality" : `${formatCount(limited)} qualities`}.`,
    maximum ? `No release over ${formatBytes(maximum * 1024 ** 2)}.` : "",
    words == null
      ? "Release profiles not read yet."
      : `${plural(words.length, "release profile")}${words.length > 0 ? `: ${words.map((w) => w.name || `#${w.id}`).join(", ")}` : ""}.`,
  ]
    .filter(Boolean)
    .join(" ");
}

function RulesTable({ id }: { id: number }) {
  const rules = useQuery({
    queryKey: ["release-filter-rules", id],
    queryFn: ({ signal }) =>
      unwrap(
        api.GET("/api/v1/instances/{id}/release-filter/rules", {
          params: { path: { id } },
          signal,
        }),
      ),
  });
  if (rules.isPending) return <Loading />;
  if (rules.isError) {
    return (
      <ErrorState
        title="Could not load the rules"
        error={rules.error}
        onRetry={() => void rules.refetch()}
      />
    );
  }
  // Passed through from the *arr as read at the last sync, so the schema only says "objects".
  const profiles = rules.data.profiles as unknown as RuleProfile[];
  const formats = rules.data.formats as unknown as RuleFormat[];
  const inUse = new Set(rules.data.in_use);
  if (profiles.length === 0) return <EmptyState title="No quality profile is known yet" />;
  return (
    <div className={s.stack}>
      <Table aria-label="Quality profiles the filter judges with">
        <thead>
          <tr>
            <th scope="col">Profile</th>
            <th scope="col">Used</th>
            <th scope="col">Upgrades</th>
            <th scope="col" className={ui.num}>
              Minimum score
            </th>
            <th scope="col" className={ui.num}>
              Cutoff score
            </th>
            <th scope="col" className={ui.num}>
              Formats scored
            </th>
          </tr>
        </thead>
        <tbody>
          {profiles.map((p) => (
            <tr key={p.id}>
              <td>{p.name}</td>
              <td>{inUse.has(p.id) ? "Yes" : "No"}</td>
              <td>{p.upgradeAllowed ? "Allowed" : "Off"}</td>
              <td className={ui.num}>{formatCount(p.minFormatScore)}</td>
              <td className={ui.num}>{formatCount(p.cutoffFormatScore)}</td>
              <td className={ui.num}>
                {formatCount(p.formatItems.filter((f) => f.score !== 0).length)}
              </td>
            </tr>
          ))}
        </tbody>
      </Table>
      <p className={cx(ui.hint, ui.flush)}>
        {plural(formats.length, "custom format")}:{" "}
        {formats
          .map((f) => `${f.name} (${plural(f.specifications.length, "condition")})`)
          .join(", ") || "none"}
        .
      </p>
      <p className={cx(ui.hint, ui.flush)}>{limitsText(rules.data.limits as unknown as Limits)}</p>
    </div>
  );
}

/** The profiles and formats as read at the last sync. Loaded on opening: most visits never do. */
export function FilterRules({ id }: { id: number }) {
  const [open, setOpen] = useState(false);
  return (
    <details onToggle={(e) => setOpen(e.currentTarget.open)}>
      <summary>What it judges with</summary>
      {open && <RulesTable id={id} />}
    </details>
  );
}
