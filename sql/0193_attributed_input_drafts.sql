BEGIN;

ALTER TABLE niccolo.investigator_input_drafts
  ADD COLUMN source_representation_id UUID,
  ADD FOREIGN KEY (workspace_id, situation_id, situation_revision, source_representation_id)
    REFERENCES niccolo.situation_revision_artifact_representations
      (workspace_id, situation_id, revision, representation_id);

COMMIT;
