-- The IMDb pass now also keeps English and Japanese titles (each row says which), so the next
-- pass must download the dataset again instead of answering "not modified".
UPDATE title_source_state SET etag = NULL, last_modified = NULL, wanted_hash = NULL WHERE source = 'imdb';
