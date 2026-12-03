BEGIN;

ALTER TABLE niccolo.situation_artifact_representations
  ADD COLUMN source_attribution JSONB
  CHECK (source_attribution IS NULL OR jsonb_typeof(source_attribution) = 'object');

COMMIT;
