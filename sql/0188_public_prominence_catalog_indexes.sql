BEGIN;

CREATE INDEX public_prominence_claim_catalog
  ON niccolo.public_prominence_records
     (workspace_id, situation_id, claim_object_id, representation_id, record_id);
CREATE INDEX public_prominence_author_catalog
  ON niccolo.public_prominence_records
     (workspace_id, situation_id, recorded_by, record_id);

COMMIT;
