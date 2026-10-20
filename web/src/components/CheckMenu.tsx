import { Menu, MenuItem, MenuSeparator } from "./Menu";
import { ui as s } from "./ui";

/** A dropdown of checkboxes for a multi-value filter. */
export function CheckMenu({
  label,
  options,
  labels,
  value,
  onChange,
}: {
  label: string;
  options: readonly string[];
  labels: Record<string, string>;
  value: string[];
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
            {value.length > 0 && <span className={s.badge}>{value.length}</span>}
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
          {labels[o] ?? o}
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
