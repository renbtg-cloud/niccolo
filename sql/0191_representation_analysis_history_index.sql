BEGIN;

CREATE INDEX situation_revision_artifact_representation_history
  ON niccolo.situation_revision_artifact_representations
     (workspace_id, situation_id, artifact_id, representation_id, revision);

COMMIT;
