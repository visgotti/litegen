-- The check of a deleted app (052) again, on another table that names one.
CREATE INDEX IF NOT EXISTS idx_request_artifacts_app ON request_artifacts(app_id);
