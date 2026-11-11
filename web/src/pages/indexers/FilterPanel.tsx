import { useEffect, useEffectEvent, useId, useState } from "react";
import { Badge, Button, Checkbox, Select, cx, ui } from "../../components/ui";
import { useDebounced } from "../../lib/hooks";
import { formatCount, plural } from "../../lib/format";
import {
  AGES,
  LIST_FILTERS,
  type Facets,
  type FacetValue,
  type Filters,
  type ListKey,
  type PasswordFilter,
  type SizeUnit,
  type View,
} from "./searchModel";
import s from "./Search.module.css";

/** Lists longer than this get a small box to narrow them. */
const LONG = 10;

/** A box whose typing reaches the filters only once it settles (the same way as the search box). */
function TypedField({
  label,
  value,
  onChange,
  unit,
}: {
  label: string;
  value: string;
  onChange: (v: string) => void;
  unit?: string;
}) {
  const id = useId();
  const [text, setText] = useState(value);
  const [synced, setSynced] = useState(value);
  const settled = useDebounced(text, 250);
  // Follow a change made elsewhere (a chip removed) without clobbering what is being typed.
  if (value !== synced) {
    setSynced(value);
    if (value !== settled) setText(value);
  }
  const settle = useEffectEvent((v: string) => {
    if (v !== synced) onChange(v);
  });
  // Only a settled new value goes up.
  useEffect(() => settle(settled), [settled]);
  return (
    <label className={s.numberField} htmlFor={id}>
      <span>{label}</span>
      <input
        id={id}
        className={ui.input}
        inputMode="decimal"
        value={text}
        maxLength={12}
        onChange={(e) => setText(e.target.value.replace(/[^0-9.]/g, ""))}
      />
      {unit && <span className={ui.hint}>{unit}</span>}
    </label>
  );
}

function FacetGroup({
  label,
  values,
  selected,
  onToggle,
}: {
  label: string;
  values: FacetValue[];
  selected: string[];
  onToggle: (value: string) => void;
}) {
  const [narrow, setNarrow] = useState("");
  const id = useId();
  // A chosen value stays listed even when the other filters leave nothing of it.
  const options: FacetValue[] = [
    ...values,
    ...selected
      .filter((v) => !values.some((x) => x.value === v))
      .map((v) => ({ value: v, label: v, count: 0 })),
  ];
  if (options.length === 0) return null;
  const words = narrow.trim().toLowerCase();
  const shown = words ? options.filter((o) => o.label.toLowerCase().includes(words)) : options;
  return (
    <fieldset className={s.facet}>
      <legend>{label}</legend>
      {options.length > LONG && (
        <input
          className={cx(ui.input, s.facetSearch)}
          type="search"
          aria-label={`Narrow the ${label.toLowerCase()} list`}
          placeholder="Narrow the list…"
          value={narrow}
          onChange={(e) => setNarrow(e.target.value.slice(0, 64))}
        />
      )}
      <ul className={s.facetList} id={id}>
        {shown.map((o) => (
          <li key={o.value}>
            <label className={ui.check}>
              <input
                type="checkbox"
                checked={selected.includes(o.value)}
                onChange={() => onToggle(o.value)}
              />
              <span className={s.facetLabel}>{o.label}</span>
              <span className={s.facetCount}>{formatCount(o.count)}</span>
            </label>
          </li>
        ))}
        {shown.length === 0 && <li className={ui.hint}>Nothing matches.</li>}
      </ul>
    </fieldset>
  );
}

/** The button that opens the filters, with how many are set. */
export function FilterToggle({
  controls,
  open,
  count,
  onToggle,
}: {
  /** The id of the panel it opens. */
  controls: string;
  open: boolean;
  count: number;
  onToggle: () => void;
}) {
  return (
    <Button
      size="sm"
      className={count > 0 ? ui.activeFilter : undefined}
      aria-expanded={open}
      aria-controls={controls}
      onClick={onToggle}
    >
      Filters
      {count > 0 && <Badge count={count} label="active" />}
      <span aria-hidden="true">{open ? "▴" : "▾"}</span>
    </Button>
  );
}

/** The filters: the facets with their counts, and the ranges. */
export function FilterPanel({
  id,
  view,
  facets,
  open,
  noSeeders,
  shown,
  onClose,
  onChange,
}: {
  id: string;
  view: View;
  facets: Facets | undefined;
  open: boolean;
  /** No indexer of this search has seeders: the box could only hide everything. */
  noSeeders: boolean;
  /** How many releases pass the filters, once known. */
  shown: number | undefined;
  onClose: () => void;
  /** Gets the new view; the page goes back to the first row. */
  onChange: (next: (view: View) => View) => void;
}) {
  const f = view.filters;
  // On the view of the moment: two fields that settle together would otherwise undo each other.
  const set = (patch: Partial<Filters>) =>
    onChange((v) => ({ ...v, offset: 0, filters: { ...v.filters, ...patch } }));
  const toggle = (key: ListKey, value: string) =>
    set({ [key]: f[key].includes(value) ? f[key].filter((x) => x !== value) : [...f[key], value] });
  return (
    <aside id={id} className={s.filters} aria-label="Filters" hidden={!open}>
      {/* The ranges and the two switches: fields in one wrapping row, each as wide as it needs.
          In the facets' grid below each took a column, the size boxes stacked three high and the
          note about seeders stood in a column of its own like a field. */}
      <div className={s.filterTop}>
        <div className={s.rangeRow}>
          <TypedField label="Size from" value={f.minSize} onChange={(v) => set({ minSize: v })} />
          <TypedField label="Size up to" value={f.maxSize} onChange={(v) => set({ maxSize: v })} />
          <label className={s.unit}>
            <span className="visually-hidden">Size unit</span>
            <Select
              value={f.sizeUnit}
              onChange={(e) => set({ sizeUnit: e.target.value as SizeUnit })}
            >
              <option value="MB">MB</option>
              <option value="GB">GB</option>
            </Select>
          </label>
        </div>
        <label className={s.selectField}>
          <span>Age</span>
          <Select value={f.maxAge} onChange={(e) => set({ maxAge: e.target.value })}>
            {AGES.map((a) => (
              <option key={a.value} value={a.value}>
                {a.label}
              </option>
            ))}
          </Select>
        </label>
        <div className={s.rangeRow}>
          {!noSeeders && (
            <TypedField
              label="Seeders at least"
              value={f.minSeeders}
              onChange={(v) => set({ minSeeders: v })}
            />
          )}
          <TypedField
            label="Downloads at least"
            value={f.minGrabs}
            onChange={(v) => set({ minGrabs: v })}
          />
        </div>
        <label className={s.selectField}>
          <span>Password protected</span>
          <Select
            value={f.password}
            onChange={(e) => set({ password: e.target.value as PasswordFilter })}
          >
            <option value="any">Any</option>
            <option value="no">Not protected</option>
            <option value="yes">Protected</option>
          </Select>
        </label>
        <div className={s.switchRow}>
          <Checkbox
            label="Playable only (Usenet, with a Play button)"
            checked={f.playable}
            onChange={(playable) => set({ playable })}
          />
          <Checkbox
            label="Freeleech only"
            checked={f.freeleech}
            onChange={(freeleech) => set({ freeleech })}
          />
        </div>
        {!noSeeders && (
          <p className={cx(ui.hint, s.filterNote)}>
            Seeders hides releases with no seeder count, such as Usenet ones.
          </p>
        )}
      </div>
      <div className={s.filterBody}>
        {LIST_FILTERS.map(({ key, facet, label }) => (
          <FacetGroup
            key={key}
            label={label}
            values={facets?.[facet] ?? []}
            selected={f[key]}
            onToggle={(v) => toggle(key, v)}
          />
        ))}
      </div>
      {/* The panel is longer than a phone's screen: the way back to the list is at its end too. */}
      <Button variant="primary" className={s.filterDone} onClick={onClose}>
        {shown === undefined ? "Show the releases" : `Show ${plural(shown, "release")}`}
      </Button>
    </aside>
  );
}
