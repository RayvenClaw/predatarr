import { CircleCheck, CircleDashed, CircleX, TriangleAlert } from "lucide-react";
import { Link } from "react-router";
import { useInstances } from "../api/queries";
import { cx } from "../components/ui";
import { connectionSummary, type ConnectionTone } from "./connectionHealth";
import s from "./Shell.module.css";

const ICON = { ok: CircleCheck, warn: TriangleAlert, danger: CircleX, neutral: CircleDashed };

/**
 * The persistent answer to "is predatarr talking to my *arr": a line in the phone menu and an icon beside the brand, in every
 * state an icon and words as well as a colour, linking to the Instances page for the detail.
 * Nothing shows until the instances load, and nothing without an enabled instance.
 */
export function ConnectionHealth({
  onNavigate,
  compact = false,
}: {
  onNavigate?: () => void;
  /** Only the icon, beside the brand: its words are the link's name and tooltip. */
  compact?: boolean;
}) {
  const instances = useInstances();
  const summary = instances.data ? connectionSummary(instances.data) : null;
  if (!summary) return null;
  const Icon = ICON[summary.tone as ConnectionTone];
  return (
    <Link
      to="/instances"
      className={cx(
        s.connections,
        compact && s.connectionsCompact,
        s[`connections-${summary.tone}`],
      )}
      onClick={onNavigate}
      aria-label={`Connections: ${summary.text}. Open Instances.`}
      title={`Connections: ${summary.text}`}
    >
      <Icon size={16} aria-hidden="true" />
      {!compact && <span>{summary.text}</span>}
    </Link>
  );
}
