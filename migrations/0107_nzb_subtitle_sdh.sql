-- Whether a saved subtitle file is for the deaf and hard of hearing (SDH), as guessed from its name
-- when it was added. The name is not kept (it often names the film), so without this a file came
-- back plain "English" on the next start. Files saved before stay 0: their names are gone.
ALTER TABLE nzb_subtitle ADD COLUMN sdh INTEGER NOT NULL DEFAULT 0 CHECK (sdh IN (0, 1));
