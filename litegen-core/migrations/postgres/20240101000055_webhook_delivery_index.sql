-- The check of a deleted app (052) again, on another table that names one.
CREATE INDEX IF NOT EXISTS idx_webhook_deliveries_app ON webhook_deliveries(app_id);
