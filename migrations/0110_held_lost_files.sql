-- The shrink guard's hold (held_items, held_stored) also covers a full sync in which many items that
-- had a file come back without one (one disk of a pool or a mount missing): `held_lost` is how many
-- lost their file in the held answer, NULL for a hold of a shrunk library. The answer is applied when
-- the next sync agrees (same item count and same number of lost files) or a person accepts it.
ALTER TABLE checkpoint ADD COLUMN held_lost INTEGER CHECK (held_lost IS NULL OR held_lost >= 0);
