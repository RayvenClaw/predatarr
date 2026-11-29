import { Link } from "react-router";
import s from "./RelatedPages.module.css";

/**
 * The four places that answer "what happened", each with the question it answers. A page shows the
 * other three, so someone who landed on the wrong one is a click from the right one.
 */
const WHAT_HAPPENED = [
  { to: "/activity", name: "Activity", answers: "searches and rescans predatarr sent" },
  { to: "/indexers/requests", name: "Request log", answers: "what each indexer returned and why" },
  { to: "/history", name: "History", answers: "how findings and fixes changed over time" },
  { to: "/logs", name: "Logs", answers: "what the server reported" },
] as const;

export type HappenedPage = (typeof WHAT_HAPPENED)[number]["to"];

export function RelatedPages({ current }: { current: HappenedPage }) {
  return (
    <nav className={s.related} aria-label="Related pages">
      <span>Also:</span>
      <ul>
        {WHAT_HAPPENED.filter((p) => p.to !== current).map((p) => (
          <li key={p.to}>
            <Link to={p.to}>{p.name}</Link> <span className={s.answers}>{p.answers}</span>
          </li>
        ))}
      </ul>
    </nav>
  );
}
