BEGIN;

ALTER TABLE niccolo.public_prominence_withdrawals ADD COLUMN replacement_record_id UUID,
  ADD CONSTRAINT public_prominence_replacement_same_situation
    FOREIGN KEY (workspace_id,situation_id,replacement_record_id)
    REFERENCES niccolo.public_prominence_records(workspace_id,situation_id,record_id),
  ADD CHECK (replacement_record_id IS NULL OR replacement_record_id <> record_id);

CREATE UNIQUE INDEX public_prominence_one_predecessor
  ON niccolo.public_prominence_withdrawals (workspace_id,situation_id,replacement_record_id)
  WHERE replacement_record_id IS NOT NULL;

COMMIT;
