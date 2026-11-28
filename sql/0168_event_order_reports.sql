BEGIN;

CREATE TABLE niccolo.event_order_reports (
  workspace_id UUID NOT NULL,
  situation_id UUID NOT NULL,
  report_id UUID NOT NULL,
  earlier_object_id UUID NOT NULL,
  earlier_representation_id UUID NOT NULL,
  later_object_id UUID NOT NULL,
  later_representation_id UUID NOT NULL,
  source_object_id UUID NOT NULL,
  source_representation_id UUID NOT NULL,
  available_on DATE NOT NULL,
  recorded_by UUID NOT NULL REFERENCES niccolo_auth.principals(principal_id),
  PRIMARY KEY (workspace_id, situation_id, report_id),
  CHECK (earlier_object_id <> later_object_id),
  FOREIGN KEY (workspace_id, situation_id, earlier_object_id, earlier_representation_id)
    REFERENCES niccolo.workbench_artifact_provenance(workspace_id, situation_id, object_id, representation_id),
  FOREIGN KEY (workspace_id, situation_id, later_object_id, later_representation_id)
    REFERENCES niccolo.workbench_artifact_provenance(workspace_id, situation_id, object_id, representation_id),
  FOREIGN KEY (workspace_id, situation_id, source_object_id, source_representation_id)
    REFERENCES niccolo.workbench_artifact_provenance(workspace_id, situation_id, object_id, representation_id)
);

CREATE INDEX event_order_reports_available ON niccolo.event_order_reports (
  workspace_id, situation_id, available_on, report_id
);

GRANT SELECT, INSERT ON niccolo.event_order_reports TO niccolo_app;
ALTER TABLE niccolo.event_order_reports ENABLE ROW LEVEL SECURITY;
ALTER TABLE niccolo.event_order_reports FORCE ROW LEVEL SECURITY;
CREATE POLICY workspace_filter ON niccolo.event_order_reports
  USING (workspace_id = NULLIF(current_setting('niccolo.workspace_id', true), '')::uuid)
  WITH CHECK (workspace_id = NULLIF(current_setting('niccolo.workspace_id', true), '')::uuid);
CREATE POLICY api_read_gate ON niccolo.event_order_reports AS RESTRICTIVE
  FOR SELECT TO niccolo_api USING (niccolo_auth.rls_credential_allows(workspace_id, 'read'));
CREATE POLICY api_write_insert_gate ON niccolo.event_order_reports AS RESTRICTIVE
  FOR INSERT TO niccolo_api WITH CHECK (niccolo_auth.rls_credential_allows(workspace_id, 'write'));
CREATE POLICY api_write_update_gate ON niccolo.event_order_reports AS RESTRICTIVE
  FOR UPDATE TO niccolo_api USING (false) WITH CHECK (false);
CREATE POLICY api_write_delete_gate ON niccolo.event_order_reports AS RESTRICTIVE
  FOR DELETE TO niccolo_api USING (false);

COMMIT;
