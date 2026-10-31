import { Menu, MenuItem, MenuSeparator } from "./Menu";
import { formatCount } from "../lib/format";
import { Badge, ui as s } from "./ui";

/** A dropdown of checkboxes for a multi-value filter. */
export function CheckMenu({
  label,
  options,
  labels,
  value,
  counts,
  onChange,
}: {
  label: string;
  options: readonly string[];
  labels: Record<string, string>;
  value: string[];
  /** Beside each option, e.g. how many match it. */
  counts?: Record<string, number>;
  onChange: (v: string[]) => void;
}) {
  return (
    <Menu
      button={{
        size: "sm",
        className: value.length ? s.activeFilter : undefined,
        children: (
          <>
            {label}
            {value.length > 0 && <Badge count={value.length} />}
            <span aria-hidden="true">▾</span>
          </>
        ),
      }}
    >
      {options.map((o) => (
        <MenuItem
          key={o}
          type="checkbox"
          checked={value.includes(o)}
          onSelect={() =>
            onChange(options.filter((x) => (x === o ? !value.includes(o) : value.includes(x))))
          }
        >
          <span>{labels[o] ?? o}</span>
          {counts && <span className={s.menuCount}>{formatCount(counts[o] ?? 0)}</span>}
        </MenuItem>
      ))}
      {value.length > 0 && (
        <>
          <MenuSeparator />
          <MenuItem onSelect={() => onChange([])}>Clear</MenuItem>
        </>
      )}
    </Menu>
  );
}
