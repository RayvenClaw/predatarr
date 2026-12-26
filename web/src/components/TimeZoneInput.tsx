import { useMemo } from "react";
import { Combobox } from "./Combobox";
import { Button, type FieldControlProps } from "./ui";
import s from "./TimeZoneInput.module.css";

/** This browser's zone; undefined when it does not tell one by name. */
function browserZone(): string | undefined {
  const zone = Intl.DateTimeFormat().resolvedOptions().timeZone;
  return zone === "UTC" || zone?.includes("/") ? zone : undefined;
}

/** The zones this browser knows. The server knows them all, old names too. */
function zoneNames(): string[] {
  // In TypeScript's ES2023 types, and in every browser since 2022.
  const { supportedValuesOf } = Intl as { supportedValuesOf?: (key: "timeZone") => string[] };
  return supportedValuesOf?.("timeZone") ?? [];
}

/**
 * Picks an IANA time zone by its name, with a shortcut for this browser's own. An empty value
 * stands for a fixed offset from UTC, set beside it.
 */
export function TimeZoneInput({
  value,
  onChange,
  disabled,
  ...controlProps
}: {
  value: string;
  onChange: (zone: string) => void;
  disabled?: boolean;
} & FieldControlProps) {
  const here = browserZone();
  const options = useMemo(() => {
    const names = new Set(["UTC", ...zoneNames()]);
    if (here) names.add(here);
    if (value) names.add(value);
    return [
      { value: "", label: "Fixed UTC offset" },
      ...[...names].map((z) => ({ value: z, label: z.replaceAll("_", " ") })),
    ];
  }, [here, value]);
  return (
    <div className={s.zone}>
      <Combobox
        {...controlProps}
        options={options}
        value={value}
        onChange={onChange}
        disabled={disabled}
      />
      {here && (
        <Button disabled={disabled} onClick={() => onChange(here)}>
          Use this browser's time zone
        </Button>
      )}
    </div>
  );
}
