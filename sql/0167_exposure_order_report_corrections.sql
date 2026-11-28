BEGIN;

ALTER TABLE niccolo.exposure_order_report_withdrawals
  ADD COLUMN replacement_report_id UUID,
  ADD CONSTRAINT exposure_order_replacement_is_distinct
    CHECK (report_id <> replacement_report_id),
  ADD CONSTRAINT exposure_order_replacement_has_one_predecessor
    UNIQUE (workspace_id, situation_id, replacement_report_id),
  ADD CONSTRAINT exposure_order_replacement_in_situation
    FOREIGN KEY (workspace_id, situation_id, replacement_report_id)
    REFERENCES niccolo.exposure_order_reports(workspace_id, situation_id, report_id);

COMMIT;
