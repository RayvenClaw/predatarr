import { Link } from "react-router";
import { Card, Chip, PageHeader } from "../../components/ui";
import s from "./Indexers.module.css";

interface Stage {
  title: string;
  built: boolean;
  what: string;
  details: string[];
  to?: { path: string; label: string };
}

/** The path of one indexer request through predatarr, in the order it takes (docs/specs/indexer-proxy.md). */
const STAGES: Stage[] = [
  {
    title: "1. Request from Radarr or Sonarr",
    built: true,
    what: "Each instance talks to predatarr as if it were an indexer, on its own proxy address and key.",
    details: [
      "Only known operations and parameters get through; everything else is refused, never forwarded.",
      "Categories are cut down to the ones the instance was given.",
    ],
    to: { path: "/indexers/sync", label: "Index sync" },
  },
  {
    title: "2. Cache",
    built: true,
    what: "An equal request is answered from the cache, so the indexer is not asked twice.",
    details: [
      "Identical requests arriving together share one call to the indexer.",
      "When an indexer fails or is rate limited, an older copy of the answer is served, or else an empty page: the *arr never gets an error.",
      "Before a hunt, the cached searches for that item are dropped so it sees fresh results.",
    ],
    to: { path: "/indexers/cache", label: "Cache and health" },
  },
  {
    title: "3. Indexer call, limits and health",
    built: true,
    what: "A miss goes to the indexer within its daily budget, spacing and concurrency limits.",
    details: [
      "Failures back an indexer off inside predatarr. The *arr never sees an indexer fail, so it never benches one, and hunts wait while no linked indexer can search.",
      "The calls and their outcomes feed the statistics.",
    ],
    to: { path: "/indexers/stats", label: "Indexer statistics" },
  },
  {
    title: "4. Enrich with language titles",
    built: true,
    what: "Your library's titles in the languages you pick widen what is searched and recognised.",
    details: [
      "A search by id can add text searches under the other titles of the item.",
      "A release named by a local title is matched to the item and, if you chose so, renamed to the *arr's title.",
      "Only the languages switched on for the instance are used.",
    ],
    to: { path: "/titles", label: "Language titles" },
  },
  {
    title: "5. Filter per instance",
    built: true,
    what: "Releases the instance would reject anyway are removed before they reach it.",
    details: [
      "Each release is judged against the instance's quality profile and custom formats, and if you chose so, against the item's file: no upgrade, no release.",
      "Only releases predatarr is sure about are removed; anything it cannot judge for certain goes on to the instance.",
      "Each instance gets its own filtered answer; the cached indexer answer stays shared. Off until switched on, and it starts by only recording.",
    ],
    to: { path: "/indexers/filter", label: "Release filter" },
  },
  {
    title: "6. Answer",
    built: true,
    what: "The result goes back to the instance, marked as a cache hit, miss or older copy.",
    details: [
      "Downloads are passed on to the indexer's download link.",
      "Every answer is counted per hour: where it came from and how long predatarr took.",
    ],
    to: { path: "/smart-indexing/stats", label: "Answer statistics" },
  },
];

export function SmartIndexingPage() {
  return (
    <>
      <PageHeader
        title="Smart indexing flow"
        description="How a request from Radarr or Sonarr is cached, enriched and filtered on its way through predatarr."
      />
      <ol className={s.flow}>
        {STAGES.map((st) => (
          <li key={st.title}>
            <Card className={s.stage}>
              <h2 className={s.stageTitle}>
                {st.title}{" "}
                <Chip tone={st.built ? "ok" : "outline"}>{st.built ? "Working" : "Planned"}</Chip>
              </h2>
              <p>{st.what}</p>
              <ul>
                {st.details.map((d) => (
                  <li key={d}>{d}</li>
                ))}
              </ul>
              {st.to && <Link to={st.to.path}>{st.to.label}</Link>}
            </Card>
          </li>
        ))}
      </ol>
    </>
  );
}
