BEGIN;

CREATE INDEX chronology_snapshot_input_lookup
  ON niccolo.chronology_comparison_snapshots USING GIN (input jsonb_path_ops);

CREATE INDEX chronology_snapshot_result_lookup
  ON niccolo.chronology_comparison_snapshots USING GIN (result jsonb_path_ops);

COMMIT;
