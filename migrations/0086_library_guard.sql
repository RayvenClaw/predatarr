-- A sync that finds far fewer items than are stored is held back (docs/SPEC.md §5.1): what the *arr
-- answered and what is stored, so the same answer a second time (or a person's confirmation) applies it.
ALTER TABLE checkpoint ADD COLUMN held_items INTEGER;
ALTER TABLE checkpoint ADD COLUMN held_stored INTEGER;
ALTER TABLE checkpoint ADD COLUMN held_confirmed INTEGER NOT NULL DEFAULT 0;
