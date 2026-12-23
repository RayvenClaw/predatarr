import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, ApiError, unwrap } from "../../api/client";
import type { components } from "../../api/schema";
import { Card, Chip, ErrorState, ErrorText, RelTime, Select, Table, ui } from "../../components/ui";
import { libraryKeys } from "./queries";
import s from "./Library.module.css";

type Report = components["schemas"]["DubReport"];
type Scope = components["schemas"]["DubScope"];
type Language = components["schemas"]["DubLanguage"];
const STATE: Record<Language["state"], ["ok" | "warn" | "danger" | "neutral", string]> = {
  marked_available: ["ok", "Marked as available"],
  on_disk: ["ok", "On disk"],
  seen: ["ok", "Release seen"],
  marked_none: ["danger", "Marked as not available"],
  none_found: ["warn", "None found"],
  unknown: ["neutral", "Not known yet"],
};

const mark = (state: Language["state"]) =>
  state === "marked_available" ? "yes" : state === "marked_none" ? "no" : "auto";

const VALUE = { yes: true, no: false, auto: null } as const;

function ScopeRow({
  scope,
  onMark,
  busy,
}: {
  scope: Scope;
  onMark: (lang: string, available: boolean | null) => void;
  busy: boolean;
}) {
  const label =
    scope.season < 0 ? "Whole title" : scope.season === 0 ? "Specials" : `Season ${scope.season}`;
  return (
    <tr>
      <th scope="row">{label}</th>
      <td className={ui.cellLong}>
        <ul className={s.dubLanguages}>
          {scope.languages.map((l) => (
            <li key={l.lang} title={l.release ?? undefined}>
              <span>{l.name}</span>
              <Chip tone={STATE[l.state][0]}>{STATE[l.state][1]}</Chip>
              <Select
                aria-label={`${l.name}, ${label}`}
                value={mark(l.state)}
                disabled={busy}
                onChange={(e) => onMark(l.lang, VALUE[e.target.value as keyof typeof VALUE])}
              >
                <option value="auto">Go by what is found</option>
                <option value="yes">Available in this language</option>
                <option value="no">Not available in this language</option>
              </Select>
            </li>
          ))}
        </ul>
      </td>
      <td>
        {scope.search_days > 0 ? (
          <>
            Searched on {scope.search_days} {scope.search_days === 1 ? "day" : "days"}, last{" "}
            <RelTime at={scope.last_search_at} empty="never" />
          </>
        ) : (
          <span className={s.muted}>Not searched yet</span>
        )}
      </td>
    </tr>
  );
}

/** Which languages the title can be had in, and what a person says about it. */
export function DubsPanel({ id }: { id: number }) {
  const qc = useQueryClient();
  const key = libraryKeys.dubs(id);
  const q = useQuery({
    queryKey: key,
    queryFn: ({ signal }) =>
      unwrap(api.GET("/api/v1/library/{id}/dubs", { params: { path: { id } }, signal })),
  });
  const set = useMutation({
    mutationFn: (m: { season: number | null; lang: string; available: boolean | null }) =>
      unwrap(api.PUT("/api/v1/library/{id}/dubs", { params: { path: { id } }, body: m })),
    onSuccess: (report: Report) => {
      qc.setQueryData(key, report);
      void qc.invalidateQueries({ queryKey: libraryKeys.title(id), exact: true });
    },
  });
  const report = q.data;
  // A 404 is a title with no record to tell about, like one with no languages.
  if (q.isError && !report && !(q.error instanceof ApiError && q.error.status === 404)) {
    return (
      <Card aria-label="Audio languages">
        <h2 className={ui.cardTitle}>Audio languages</h2>
        <ErrorState stale error={q.error} onRetry={() => void q.refetch()} />
      </Card>
    );
  }
  if (!report || report.mode === "off") return null;
  const scopes = report.scopes.filter((scope) => scope.languages.length > 0);
  if (scopes.length === 0) return null;
  return (
    <Card aria-label="Audio languages">
      <h2 className={ui.cardTitle}>Audio languages</h2>
      <p className={s.muted}>
        A language counts as not available once searches on {report.search_days} days brought no
        release in it{report.mode === "log" ? ". This only warns for now" : ""}. One release ends
        that.
      </p>
      {/* Without the box of a wide table: three short columns fit beside the details. */}
      <Table aria-label="Audio languages by part" className={s.dubs}>
        <thead>
          <tr>
            <th scope="col">Part</th>
            <th scope="col">Languages</th>
            <th scope="col">Searches</th>
          </tr>
        </thead>
        <tbody>
          {scopes.map((scope) => (
            <ScopeRow
              key={scope.season}
              scope={scope}
              busy={set.isPending}
              onMark={(lang, available) =>
                set.mutate({ season: scope.season < 0 ? null : scope.season, lang, available })
              }
            />
          ))}
        </tbody>
      </Table>
      {set.error ? <ErrorText error={set.error} /> : null}
    </Card>
  );
}
