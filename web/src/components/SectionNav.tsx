import { Chip, ui } from "./ui";

/** Jumps to a section of a long page; `on`, where given, shows whether that feature is on. */
export function SectionNav({
  label,
  sections,
}: {
  label: string;
  /** `id`: the element to jump to, focusable with tabIndex -1. */
  sections: { id: string; title: string; on?: boolean | null }[];
}) {
  return (
    <nav aria-label={label} className={ui.sectionNav}>
      {sections.map((sec) => (
        <button
          key={sec.id}
          type="button"
          className={ui.sectionLink}
          onClick={() => {
            const el = document.getElementById(sec.id);
            const still = matchMedia("(prefers-reduced-motion: reduce)").matches;
            el?.scrollIntoView({ behavior: still ? "auto" : "smooth", block: "start" });
            el?.focus({ preventScroll: true });
          }}
        >
          {sec.title}
          {sec.on != null && " "}
          {sec.on != null && <Chip tone={sec.on ? "ok" : "neutral"}>{sec.on ? "On" : "Off"}</Chip>}
        </button>
      ))}
    </nav>
  );
}
