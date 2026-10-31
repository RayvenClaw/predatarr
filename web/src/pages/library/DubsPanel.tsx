import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, unwrap } from "../../api/client";
import type { components } from "../../api/schema";
import { Card, Chip, ErrorText, RelTime, Select, ui } from "../../components/ui";
import { libraryKeys } from "./queries";
import s from "./Library.module.css";

type Report = components["schemas"]["DubReport"];
type Scope = components["schemas"]["DubScope"];
type Language = components["schemas"]["DubLanguage"];
const STATE: Record<Language["state"], ["ok" | "warn" | "danger" | "neutral", string]> = {
  marked_available: ["ok", "Marked as dubbed"],
  on_disk: ["ok", "On disk"],
  seen: ["ok", "Release seen"],
  marked_none: ["danger", "Marked as not dubbed"],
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
      <td>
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
                <option value="yes">It has a dub</option>
                <option value="no">It has no dub</option>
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
  if (!report || report.mode === "off") return null;
  const scopes = report.scopes.filter((scope) => scope.languages.length > 0);
  if (scopes.length === 0) return null;
  return (
    <Card aria-label="Dubs">
      <h2 className={ui.cardTitle}>Dubs</h2>
      <p className={s.muted}>
        A language counts as not dubbed once searches on {report.search_days} days brought no
        release in it{report.mode === "log" ? ". This only warns for now" : ""}. One release ends
        that.
      </p>
      <div className={ui.tableWrap}>
        <table className={ui.table} aria-label="Dubs by part">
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
        </table>
      </div>
      {set.error ? <ErrorText error={set.error} /> : null}
    </Card>
  );
}
