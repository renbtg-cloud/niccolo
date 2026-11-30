BEGIN;

CREATE INDEX artifact_representation_catalog
  ON niccolo.situation_artifact_representations
    (workspace_id,situation_id,artifact_id,representation_id);

COMMIT;
