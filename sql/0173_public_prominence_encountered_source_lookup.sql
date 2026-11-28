BEGIN;

CREATE INDEX public_prominence_encountered_source_lookup
ON niccolo.public_prominence_records
  (workspace_id,situation_id,encountered_object_id,encountered_representation_id,record_id)
WHERE encountered_object_id IS NOT NULL;

COMMIT;
