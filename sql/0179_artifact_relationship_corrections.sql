BEGIN;

ALTER TABLE niccolo.artifact_relationship_withdrawals ADD COLUMN replacement_relationship_id UUID,
  ADD CONSTRAINT artifact_relationship_replacement_same_situation
    FOREIGN KEY (workspace_id,situation_id,replacement_relationship_id)
    REFERENCES niccolo.situation_artifact_relationships(workspace_id,situation_id,relationship_id),
  ADD CHECK (replacement_relationship_id IS NULL OR replacement_relationship_id <> relationship_id);

CREATE UNIQUE INDEX artifact_relationship_one_predecessor
  ON niccolo.artifact_relationship_withdrawals(workspace_id,situation_id,replacement_relationship_id)
  WHERE replacement_relationship_id IS NOT NULL;

COMMIT;
