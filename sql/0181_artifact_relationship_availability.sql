BEGIN;

ALTER TABLE niccolo.situation_artifact_relationships
  ADD COLUMN available_on DATE,
  ADD CONSTRAINT artifact_relationship_availability_date
    CHECK (available_on BETWEEN DATE '0001-01-01' AND DATE '9999-12-31');

COMMIT;
