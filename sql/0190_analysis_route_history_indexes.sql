BEGIN;

CREATE INDEX situation_analysis_snapshots_route_history_order
  ON niccolo.situation_analysis_snapshots
     (workspace_id, situation_id, created_at DESC, analysis_id DESC)
  WHERE workbench_support_basis IS NOT NULL;

CREATE INDEX situation_analysis_snapshots_route_basis
  ON niccolo.situation_analysis_snapshots
  USING gin (workbench_support_basis jsonb_path_ops)
  WHERE workbench_support_basis IS NOT NULL;

COMMIT;
