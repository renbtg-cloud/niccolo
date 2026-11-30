# Workbench evidence in archived analyses

The endpoints below use the prefix `/v1/workspaces/{workspace}/situations/{situation}` and require workspace read permission. They return records for the selected Situation.

## Record the investigator's route choice

`POST /epistemic/route-use-decisions/{event}` requires workspace write permission. Supply the exact `argument_id` and `grounding_set_id`, a `disposition` of `USE` or `SUSPEND`, a `rationale`, and `basis_object_ids` containing one to sixteen distinct objects from the addressed Situation. The server records the selected object identities and their linked representations at the time of the decision. Each object lists up to sixteen representation IDs and indicates when more links were present.

Send `expected_route_state` as `{"state":"NO_DECISION"}` for an untouched route or `{"state":"DECISION","event_id":"<uuid>"}` for a route with an earlier choice. A stale state returns `409`. An exact retry returns the recorded event. The decision governs availability in subsequent freezes and keeps the earlier material and decisions available for review.

`GET /epistemic/route-use-decisions/{event}` returns the decision and its neighboring events on the same route. In the collection, `basis_kind=INVESTIGATOR` selects investigator reviews. Add `basis_id` to filter by one of the selected objects.

## Compare an analysis with the current Situation

`GET /analysis-snapshots/{analysis}/delta` reports `workbench_route_use_changes`. Each record identifies the authored conclusion, the exact route, the frozen and current dispositions, the recorded decision identifiers when available, and the published claims that cited the route. A return to the frozen disposition clears that route from the live list. Earlier decisions remain individually available in the [Alder Bend route-use history](../product/ALDER_BEND_SITUATION_BIBLE.md#histórico-e-confirmação-de-decisões-de-rota).

`workbench_route_coverage` distinguishes a complete or partial frozen route projection from a missing projection. The `newly_recorded_shared_origins` list identifies a possible common source and its declared derivations. `matching_frozen_routes` identifies the routes present in the earlier input. `shared_origin_comparison_is_partial` signals a limit in the comparison.

## Compare a reanalysis with its archived parent

`GET /analysis-snapshots/{analysis}/reanalysis-revision` compares two frozen route projections. It shows coverage on both sides, disposition and recorded decision changes, and exact ground-to-representation links that changed where the recorded links are comparable. Published claim IDs are reported separately for each analysis. An absent route state means no entry for that route in that archive. A live suspension or restoration leaves both frozen projections intact.

## Find analyses by route or passage

| Starting point | GET path | Optional filters |
| --- | --- | --- |
| Exact authored support route | `/epistemic/arguments/{argument}/grounding/{grounding}/analysis-history` | `cited`, `suspended`, `decision_event_id` |
| Exact attributed representation | `/artifacts/{artifact}/representations/{representation}/analysis-history` | `grounded`, `common_origin`, `cited` |

Both lists return newest frozen inputs first. Set `limit` from 1 to 100, with 25 as the default. Pass a returned `next_before` as `before` to get the next page.

Route history distinguishes a route's presence in an input from a claim's explicit citation in a published output. Representation history identifies the exact recorded grounds that link to the passage and any published claims that cite those routes. It separately lists conclusions for which the passage was recorded as a possible common origin. The boolean filters match these recorded links. A representation can be present in the input revision with no Workbench ground or explicit claim citation.
