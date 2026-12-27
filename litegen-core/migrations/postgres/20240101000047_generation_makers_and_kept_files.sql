-- 1. Who made a generation. `user_id` is the person signed in when it was made,
--    or the owner of the API key that made it; NULL for the master key's and
--    for an org's own keys. A person who may read only their own generations
--    reads those they made, and those of the keys they own. 049 fills it in
--    for the generations there are.
--
-- 2. What a delete couldn't reach. `files_left` is how many of a generation's
--    kept files were in a store litegen no longer has (an app's former
--    bucket, say) when the rest were deleted (`files_deleted_at`). NULL when
--    none were.
--
-- 3. Where a file to delete is: the store that has it (`store`, as the store
--    names itself) and its key there (`object_key`). The URL it was given
--    stops naming it once litegen's address changes. Uploads waiting now are
--    in litegen's own store, under the key their URL ends in. (Not one made
--    from `scope` and `tenant_id`: a deleted org's uploads are filed under the
--    org, and stored under its apps.)
--
-- Nothing slow belongs in here: `generations` can't be read from its first
-- ALTER to the end of this transaction, and a job's caller waits meanwhile.
-- What reads a whole table is in 049, and the indexes are in 051 and after.

ALTER TABLE generations ADD COLUMN IF NOT EXISTS user_id TEXT;
ALTER TABLE generations ADD COLUMN IF NOT EXISTS files_left INTEGER;

ALTER TABLE tenant_file_deletions ADD COLUMN IF NOT EXISTS store TEXT;
ALTER TABLE tenant_file_deletions ADD COLUMN IF NOT EXISTS object_key TEXT;
UPDATE tenant_file_deletions
SET object_key = substring(url from 'litegen/uploads/[^?]*')
WHERE size_bytes IS NOT NULL;
