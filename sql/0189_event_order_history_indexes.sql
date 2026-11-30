BEGIN;

CREATE INDEX event_order_reports_source_catalog
  ON niccolo.event_order_reports
     (workspace_id, situation_id, source_object_id, source_representation_id, report_id);
CREATE INDEX event_order_reports_author_catalog
  ON niccolo.event_order_reports
     (workspace_id, situation_id, recorded_by, report_id);

COMMIT;
