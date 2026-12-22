import type { SelectHTMLAttributes } from "react";
import { useInstances } from "../api/queries";
import { Select } from "./ui";

/**
 * The filter by instance. With no list to offer, its closed face says why rather than reading
 * "All instances", which is what an empty list would look like too.
 */
export function InstanceSelect({
  value,
  onChange,
  kind,
  ...rest
}: Omit<SelectHTMLAttributes<HTMLSelectElement>, "value" | "onChange"> & {
  value: number | null;
  onChange: (instance: number | null) => void;
  /** Offer only these. */
  kind?: "radarr" | "sonarr";
}) {
  const instances = useInstances();
  const failed = instances.isError && !instances.data;
  return (
    <Select
      {...rest}
      value={value ?? ""}
      onChange={(e) => onChange(e.target.value ? Number(e.target.value) : null)}
    >
      <option value="">{failed ? "Could not load the instances" : "All instances"}</option>
      {instances.data
        ?.filter((i) => !kind || i.kind === kind)
        .map((i) => (
          <option key={i.id} value={i.id}>
            {i.name}
          </option>
        ))}
    </Select>
  );
}
