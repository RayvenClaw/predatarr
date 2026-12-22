import { BLOCKED_LABEL, KIND_LABEL, label, STATUS_LABEL } from "../lib/format";
import { Chip, type Tone } from "./ui";

const STATUS_STYLE: Record<string, [Tone, string]> = {
  ok: ["ok", "✓"],
  violation: ["danger", "✕"],
  missing: ["warn", "∅"],
  unknown: ["neutral", "?"],
  excluded: ["outline", "–"],
  ignored: ["outline", "⊘"],
};

export function StatusChip({ status }: { status: string }) {
  const [tone, icon] = STATUS_STYLE[status] ?? ["neutral", "•"];
  return (
    <Chip tone={tone} icon={icon}>
      {label(STATUS_LABEL, status)}
    </Chip>
  );
}

const KIND_ICON: Record<string, string> = { audio: "♪", subtitle: "≡", quality: "◇", missing: "∅" };

/** One chip per violation kind; an item with no file already says so in its status chip. */
export function KindChips({ status, kinds }: { status: string; kinds: string[] }) {
  const shown = status === "missing" ? kinds.filter((k) => k !== "missing") : kinds;
  return (
    <>
      {shown.map((k) => (
        <Chip key={k} tone={status === "violation" ? "danger" : "neutral"} icon={KIND_ICON[k]}>
          {label(KIND_LABEL, k)}
        </Chip>
      ))}
    </>
  );
}

export function StatusChips({
  status,
  kinds,
  blocked,
  inferred,
  waived,
}: {
  status: string;
  kinds: string[];
  blocked?: string | null;
  inferred?: boolean;
  /** Kinds a waiver took off the finding. */
  waived?: string[];
}) {
  return (
    <>
      <StatusChip status={status} />
      <KindChips status={status} kinds={kinds} />
      {blocked && (
        <Chip tone="warn" icon="!" title={label(BLOCKED_LABEL, blocked)}>
          Blocked
        </Chip>
      )}
      {waived && waived.length > 0 && (
        <Chip
          tone="outline"
          icon="⊘"
          title={`Waived: ${waived.map((k) => label(KIND_LABEL, k)).join(", ")}`}
        >
          Waived
        </Chip>
      )}
      {inferred && (
        <Chip tone="outline" icon="~" title="Audio language inferred from the release name">
          Inferred
        </Chip>
      )}
    </>
  );
}
