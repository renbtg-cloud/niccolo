BEGIN;

CREATE TABLE niccolo.chronology_comparison_snapshots (
  workspace_id UUID NOT NULL,
  situation_id UUID NOT NULL,
  snapshot_id UUID NOT NULL,
  input JSONB NOT NULL CHECK (jsonb_typeof(input) = 'object'),
  result JSONB NOT NULL CHECK (jsonb_typeof(result) = 'object'),
  result_sha256 TEXT NOT NULL CHECK (result_sha256 ~ '^[0-9a-f]{64}$'),
  recorded_by UUID NOT NULL REFERENCES niccolo_auth.principals(principal_id),
  recorded_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
  PRIMARY KEY (workspace_id, situation_id, snapshot_id),
  FOREIGN KEY (workspace_id, situation_id)
    REFERENCES niccolo.situations(workspace_id, situation_id)
);

GRANT SELECT, INSERT ON niccolo.chronology_comparison_snapshots TO niccolo_app;
ALTER TABLE niccolo.chronology_comparison_snapshots ENABLE ROW LEVEL SECURITY;
ALTER TABLE niccolo.chronology_comparison_snapshots FORCE ROW LEVEL SECURITY;
CREATE POLICY workspace_filter ON niccolo.chronology_comparison_snapshots
  USING (workspace_id = NULLIF(current_setting('niccolo.workspace_id', true), '')::uuid)
  WITH CHECK (workspace_id = NULLIF(current_setting('niccolo.workspace_id', true), '')::uuid);
CREATE POLICY api_read_gate ON niccolo.chronology_comparison_snapshots AS RESTRICTIVE
  FOR SELECT TO niccolo_api USING (niccolo_auth.rls_credential_allows(workspace_id, 'read'));
CREATE POLICY api_write_insert_gate ON niccolo.chronology_comparison_snapshots AS RESTRICTIVE
  FOR INSERT TO niccolo_api WITH CHECK (niccolo_auth.rls_credential_allows(workspace_id, 'write'));
CREATE POLICY api_write_update_gate ON niccolo.chronology_comparison_snapshots AS RESTRICTIVE
  FOR UPDATE TO niccolo_api USING (false) WITH CHECK (false);
CREATE POLICY api_write_delete_gate ON niccolo.chronology_comparison_snapshots AS RESTRICTIVE
  FOR DELETE TO niccolo_api USING (false);

COMMIT;
