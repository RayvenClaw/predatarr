import * as Menu from "@radix-ui/react-dropdown-menu";
import s from "./CheckMenu.module.css";
import { Button } from "./ui";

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
    <Menu.Root>
      <Menu.Trigger asChild>
        <Button size="sm" className={value.length ? s.active : undefined}>
          {label}
          {value.length > 0 && <span className={s.badge}>{value.length}</span>}
          <span aria-hidden="true">▾</span>
        </Button>
      </Menu.Trigger>
      <Menu.Portal>
        <Menu.Content className={s.menu} align="start" sideOffset={4}>
          {options.map((o) => (
            <Menu.CheckboxItem
              key={o}
              className={s.item}
              checked={value.includes(o)}
              onSelect={(e) => e.preventDefault()}
              onCheckedChange={(c) =>
                onChange(options.filter((x) => (x === o ? c : value.includes(x))))
              }
            >
              <Menu.ItemIndicator className={s.check}>✓</Menu.ItemIndicator>
              {labels[o] ?? o}
            </Menu.CheckboxItem>
          ))}
          {value.length > 0 && (
            <>
              <Menu.Separator className={s.sep} />
              <Menu.Item className={s.item} onSelect={() => onChange([])}>
                Clear
              </Menu.Item>
            </>
          )}
        </Menu.Content>
      </Menu.Portal>
    </Menu.Root>
  );
}
