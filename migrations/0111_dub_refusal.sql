-- A release in a language was seen for a scope, but the item's own quality profile surely
-- rejects it (docs/specs/dub-availability.md §4.1). One row per scope and language: `rule` names
-- why the first refused release was refused, and is NULL once a release the profile may take was
-- seen. `profile_id` is the profile that judged; a different one judges afresh.
CREATE TABLE dub_refusal (
    media_id   INTEGER NOT NULL REFERENCES media_title(id) ON DELETE CASCADE,
    season     INTEGER NOT NULL,
    lang       TEXT    NOT NULL,
    profile_id INTEGER NOT NULL,
    rule       TEXT CHECK (rule IN ('quality_not_allowed', 'below_min_format_score', 'not_an_upgrade')),
    -- What the indexer called it, to check by hand.
    release    TEXT    NOT NULL,
    at         INTEGER NOT NULL,
    PRIMARY KEY (media_id, season, lang)
) STRICT, WITHOUT ROWID;

-- A change to the instance's profiles or custom formats can turn a refusal into a grab: what was
-- judged under the old ones is forgotten.
CREATE TRIGGER dub_refusal_profiles_changed AFTER UPDATE OF profiles_json, custom_formats_json ON arr_cache
WHEN old.profiles_json IS NOT new.profiles_json OR old.custom_formats_json IS NOT new.custom_formats_json BEGIN
    DELETE FROM dub_refusal WHERE media_id IN (SELECT id FROM media_title WHERE instance_id = new.instance_id);
END;
