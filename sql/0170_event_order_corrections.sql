BEGIN;

ALTER TABLE niccolo.event_order_withdrawals
  ADD COLUMN replacement_report_id UUID,
  ADD CONSTRAINT event_order_correction_is_distinct CHECK (report_id <> replacement_report_id),
  ADD CONSTRAINT event_order_correction_has_one_predecessor
    UNIQUE (workspace_id, situation_id, replacement_report_id),
  ADD CONSTRAINT event_order_correction_in_situation
    FOREIGN KEY (workspace_id, situation_id, replacement_report_id)
    REFERENCES niccolo.event_order_reports(workspace_id, situation_id, report_id);

COMMIT;
