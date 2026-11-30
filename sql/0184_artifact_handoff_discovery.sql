BEGIN;

CREATE INDEX artifact_representation_transfers_outgoing
  ON niccolo.artifact_representation_transfers
    (workspace_id,source_situation_id,target_situation_id,transfer_id);

COMMIT;
