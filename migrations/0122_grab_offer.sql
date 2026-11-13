-- Which other indexers offered a release the *arr downloaded (indexer-proxy spec §8.3.1): what an
-- indexer alone brought, for the question which account could be cancelled.
CREATE TABLE grab_offer (
    id          INTEGER PRIMARY KEY,
    at          INTEGER NOT NULL,
    instance_id INTEGER NOT NULL REFERENCES instance(id) ON DELETE CASCADE,
    -- The indexer that served the download.
    indexer_id  INTEGER NOT NULL REFERENCES indexer(id) ON DELETE CASCADE,
    -- The release as the indexer named it, and as the *arr got it when predatarr renamed it.
    title       TEXT    NOT NULL,
    sent_title  TEXT,
    -- NULL until looked up. 1: a kept answer named the release, `others` is who else offered it.
    -- 0: no kept answer named it, so who else had it is not known.
    seen        INTEGER CHECK (seen IN (0, 1)),
    -- JSON array of the other indexers' ids.
    others      TEXT    NOT NULL DEFAULT '[]'
) STRICT;
CREATE INDEX grab_offer_at ON grab_offer(at);
CREATE INDEX grab_offer_instance ON grab_offer(instance_id);
CREATE INDEX grab_offer_indexer ON grab_offer(indexer_id);
CREATE INDEX grab_offer_open ON grab_offer(id) WHERE seen IS NULL;
