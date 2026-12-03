BEGIN;

ALTER TABLE niccolo.situation_analysis_outputs
  ADD COLUMN claim_representation_passages JSONB NOT NULL DEFAULT '[]'::jsonb
  CHECK (jsonb_typeof(claim_representation_passages) = 'array');

ALTER TABLE niccolo.situation_analysis_evidence_gaps
  ADD COLUMN source_target JSONB
  CHECK (source_target IS NULL OR jsonb_typeof(source_target) = 'object');

COMMIT;
