BEGIN;

ALTER TABLE niccolo.public_prominence_records
  ADD COLUMN encountered_object_id UUID,
  ADD COLUMN encountered_representation_id UUID,
  ADD CONSTRAINT prominence_encountered_source_pair CHECK (
    (encountered_object_id IS NULL AND encountered_representation_id IS NULL)
    OR (encountered_object_id IS NOT NULL AND encountered_representation_id IS NOT NULL
        AND observation = 'EXPOSURE_REPORTED')
  ),
  ADD CONSTRAINT prominence_encountered_source_in_situation
    FOREIGN KEY (workspace_id,situation_id,encountered_object_id,encountered_representation_id)
    REFERENCES niccolo.workbench_artifact_provenance(workspace_id,situation_id,object_id,representation_id);

COMMIT;
