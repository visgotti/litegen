-- What the requests of deleted applications came to. A delete takes their rows
-- out of `request_logs`, and with them they were gone from every report: whoever
-- bills by the reports lost what somebody deleted before the bill.
--
-- A row is what an organization's requests of one day (UTC, `YYYY-MM-DD`), model,
-- provider, medium and status add up to. The delete adds to it in its own
-- transaction, and the reports and statistics add it to theirs. Nothing here
-- says whose request it was or what was asked for: no application, key, person,
-- end user or tag.
--
-- A deleted organization's stay too, for whoever runs the gateway, so `org_id`
-- references nothing. `logs.retention_days` deletes them as it does the rows of
-- their day.
CREATE TABLE IF NOT EXISTS request_log_sums (
    org_id     TEXT NOT NULL,
    day        TEXT NOT NULL,
    model      TEXT NOT NULL,
    provider   TEXT NOT NULL,
    media_type TEXT NOT NULL,
    status     TEXT NOT NULL,
    requests   BIGINT NOT NULL,
    cost_usd   DOUBLE PRECISION NOT NULL,
    latency_ms BIGINT NOT NULL,
    PRIMARY KEY (org_id, day, model, provider, media_type, status)
);
