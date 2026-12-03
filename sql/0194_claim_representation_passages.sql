BEGIN;

ALTER TABLE niccolo.situation_analysis_outputs
  ADD COLUMN claim_representation_passages JSONB NOT NULL DEFAULT '[]'::jsonb
  CHECK (jsonb_typeof(claim_representation_passages) = 'array');

COMMIT;
