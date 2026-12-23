-- Uploads (docs/uploads.md): a file a caller sent through a one-use link, to
-- use as an input. It is a file to delete later, like a deleted tenant's, so
-- it is a row here from before its first byte: scope and tenant_id are who it
-- belongs to ('app', 'org' or 'platform'), generation_id is the upload's id,
-- and next_attempt_at is a day after it was sent (src/api/handlers/uploads.rs).
--
-- size_bytes is what it holds of its owner's room for uploads: the size it
-- was announced with (or the most it may be) while it arrives, then its own.
-- NULL for a deleted tenant's files, which count against nobody.
ALTER TABLE tenant_file_deletions ADD COLUMN size_bytes INTEGER;
