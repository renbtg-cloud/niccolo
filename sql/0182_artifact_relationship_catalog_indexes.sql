BEGIN;

CREATE INDEX artifact_relationship_catalog_subject
  ON niccolo.situation_artifact_relationships
    (workspace_id,situation_id,subject_artifact_id,relationship_id);

CREATE INDEX artifact_relationship_catalog_object
  ON niccolo.situation_artifact_relationships
    (workspace_id,situation_id,object_artifact_id,relationship_id);

COMMIT;
