-- What was asked for (prompt, params) out of two logs that kept it.
--
-- 1. A cancel's audit entry held the job's whole row. Nothing prunes the audit
--    log, so a prompt in it outlived its generation, and every Owner and Admin
--    could read it. An entry now says what became of the job, and no more.
--    What the old ones held (the row's `metadata` marks them) goes; who
--    cancelled which job, and when, stays.
--
-- 2. Deleting a generation left the request in the copies its webhook sent. It
--    takes it out of those too now, and this empties the copies of the ones
--    deleted before: by their row, or, where their app's retention had taken
--    the files first and the row says so, by the audit log.
--
-- Each statement changes only what still holds a request, so after a rolling
-- upgrade all three can be run again (docs/RUNBOOK.md).
UPDATE audit_log SET after_json = NULL WHERE action = 'generation.cancel' AND after_json LIKE '%"metadata"%';
UPDATE webhook_outbox SET payload_json = '{}'
WHERE payload_json LIKE '%"request"%' AND generation_id IN (
    SELECT id FROM generations WHERE files_deleted_reason = 'deleted'
    UNION SELECT target_id FROM audit_log WHERE action = 'generation.delete');
UPDATE webhook_deliveries SET payload_json = '{}'
WHERE payload_json LIKE '%"request"%' AND generation_id IN (
    SELECT id FROM generations WHERE files_deleted_reason = 'deleted'
    UNION SELECT target_id FROM audit_log WHERE action = 'generation.delete');
