BEGIN;
CREATE INDEX epistemic_route_use_decisions_route_order
  ON niccolo.epistemic_route_use_decisions
     (workspace_id, situation_id, argument_id, grounding_set_id, event_no DESC);
CREATE INDEX epistemic_route_use_decisions_author_order
  ON niccolo.epistemic_route_use_decisions
     (workspace_id, situation_id, recorded_by, event_no DESC);
COMMIT;
