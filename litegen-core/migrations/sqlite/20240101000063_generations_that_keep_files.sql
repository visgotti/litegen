-- The generations whose files litegen still keeps, by their id: what its own
-- disk's sweep goes through every hour to find those it has kept long enough
-- (`image_storage.retention_days`). It would otherwise read every generation
-- there ever was to pass over those whose files are gone.
--
-- Partial: a generation leaves it once its files are deleted.
CREATE INDEX IF NOT EXISTS idx_generations_files_kept ON generations(id) WHERE files_deleted_at IS NULL;
