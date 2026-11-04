/** The columns of the results table: what each is called, how it sorts, which show at first. */
import type { Dir, SortKey } from "./searchModel";

export interface Column {
  key: string;
  label: string;
  /** The `sort` value; none: the column cannot be sorted. */
  sort?: SortKey;
  /** The direction a first click sorts in: text ascending, numbers and dates descending. */
  first?: Dir;
  /** Shown from the start. */
  shown: boolean;
  /** Right-aligned, no wrapping. */
  numeric?: boolean;
}

/** Title and the actions are always there; the others can be hidden. */
export const COLUMNS: readonly Column[] = [
  { key: "title", label: "Title", sort: "title", first: "asc", shown: true },
  { key: "indexer", label: "Indexer", sort: "indexer", first: "asc", shown: true },
  { key: "age", label: "Age", sort: "published", first: "desc", shown: true },
  { key: "size", label: "Size", sort: "size", first: "desc", shown: true, numeric: true },
  { key: "resolution", label: "Resolution", sort: "resolution", first: "desc", shown: true },
  { key: "source", label: "Source", sort: "source", first: "asc", shown: true },
  { key: "codec", label: "Codec", sort: "codec", first: "asc", shown: true },
  { key: "audio", label: "Audio", sort: "audio", first: "asc", shown: false },
  { key: "group", label: "Group", sort: "group", first: "asc", shown: true },
  { key: "category", label: "Category", sort: "category", first: "asc", shown: false },
  { key: "grabs", label: "Downloads", sort: "grabs", first: "desc", shown: true, numeric: true },
  {
    key: "peers",
    label: "Seeders / peers",
    sort: "seeders",
    first: "desc",
    shown: true,
    numeric: true,
  },
  { key: "flags", label: "Flags", shown: true },
  { key: "files", label: "Files", sort: "files", first: "desc", shown: false, numeric: true },
  { key: "languages", label: "Languages", shown: false },
  { key: "year", label: "Year", sort: "year", first: "desc", shown: false, numeric: true },
  { key: "actions", label: "Actions", shown: true },
];

/** Columns that cannot be hidden. */
export const FIXED = ["title", "actions"] as const;

export const COLUMN_KEYS: readonly string[] = COLUMNS.map((c) => c.key);

export const DEFAULT_COLUMNS: readonly string[] = COLUMNS.filter((c) => c.shown).map((c) => c.key);

/** The column that sorts by `sort`, if any. */
export const columnOf = (sort: SortKey): Column | undefined => COLUMNS.find((c) => c.sort === sort);
