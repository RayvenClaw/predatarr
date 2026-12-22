/** The Findings views pinned to the dashboard, each with how many items it holds (SPEC §9.2.1). */
import { useQuery } from "@tanstack/react-query";
import { Link } from "react-router";
import { api, unwrap } from "../../api/client";
import { keys } from "../../api/queries";
import { Card, ui } from "../../components/ui";
import { liveStaleTime } from "../../lib/events";
import { formatCount, NO_VALUE } from "../../lib/format";
import { useSavedViews, type SavedView } from "../../lib/views";
import { parseFilters, toQuery } from "../findings/filters";
import s from "./Dashboard.module.css";

function Count({ view }: { view: SavedView }) {
  const { sort: _sort, ...query } = toQuery(parseFilters(new URLSearchParams(view.query)));
  void _sort;
  // The key Findings uses, so opening the view shows its count at once.
  const facets = useQuery({
    queryKey: [...keys.facets, query],
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/items/facets", { params: { query }, signal })),
    staleTime: liveStaleTime,
  });
  return (
    <span className={s.countValue}>{facets.data ? formatCount(facets.data.total) : NO_VALUE}</span>
  );
}

export function SavedViewsCard() {
  const views = useSavedViews();
  const pinned = views.data?.filter((v) => v.dashboard) ?? [];
  if (pinned.length === 0) return null;
  return (
    <Card aria-labelledby="views-title">
      <h2 id="views-title" className={ui.cardTitle}>
        Your views
      </h2>
      <ul className={s.counts}>
        {pinned.map((v) => (
          <li key={v.id}>
            <Link className={s.count} to={`/findings?${v.query}`}>
              <Count view={v} /> <span className={s.countLabel}>{v.name}</span>
            </Link>
          </li>
        ))}
      </ul>
    </Card>
  );
}
