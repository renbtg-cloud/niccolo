BEGIN;

CREATE INDEX exposure_order_report_scoped_source
  ON niccolo.exposure_order_reports (
    workspace_id,situation_id,exposure_record_id,
    testimony_representation_id,candidate_representation_id,
    source_object_id,source_representation_id,report_id
  );

COMMIT;
