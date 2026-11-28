BEGIN;

ALTER TABLE niccolo.event_order_reports
  ADD COLUMN same_event_rationale TEXT,
  DROP CONSTRAINT event_order_reports_check,
  ADD CONSTRAINT event_order_reports_distinct_anchors CHECK (
    (same_event_rationale IS NULL AND earlier_object_id <> later_object_id)
    OR (same_event_rationale IS NOT NULL
        AND octet_length(same_event_rationale) BETWEEN 1 AND 4096
        AND btrim(same_event_rationale) <> ''
        AND (earlier_object_id,earlier_representation_id)
            <> (later_object_id,later_representation_id))
  );

COMMIT;
