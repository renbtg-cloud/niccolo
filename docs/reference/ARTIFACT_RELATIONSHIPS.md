# Artifact relationship assertions

All routes below are relative to `/v1/workspaces/{workspace}/situations/{situation}`.
Write operations require a workspace writer. Reads require workspace read
access. The endpoints refer to artifacts already attached to the Situation.

| Operation | Route |
| --- | --- |
| Record an attributed assertion | `POST /artifact-relationships/{relationship}` |
| Inspect an exact version | `GET /artifact-relationships/{relationship}` |
| Withdraw an assertion you recorded | `POST /artifact-relationships/{relationship}/withdraw` |
| Replace an assertion you recorded | `POST /artifact-relationships/{relationship}/correct` |
| Follow correction history in either direction | `GET /artifact-relationships/{relationship}/correction-history` |
| Find assertions involving an artifact | `GET /artifacts/{artifact}/relationships` |

An assertion identifies its subject and object artifact IDs, its relationship
type, and any qualification the recorder supplied. An optional representation
ID on either endpoint limits the assertion to the specified passage.
Relationship assertions are attributed to their recorder and remain unverified.

## Dates and versions

An original assertion can specify `available_on` as a calendar date in
`YYYY-MM-DD` format. Earlier records and assertions created without this date
have unknown investigative availability. The system records `recorded_at`
separately. A replacement takes its availability date from the correction.
The withdrawal or correction date must be on or after the affected version's
known availability date.

Use `known_through` on reads to reconstruct which dated versions and
withdrawals were available at an inclusive cutoff. Omit it to inspect
currently recorded state. Same-day corrections are ordered by their explicit
predecessor and successor links. A correction installs the replacement and
retires its predecessor in one operation. Exact retries return HTTP 200.
Conflicting writes return HTTP 409.

Correction history returns up to 32 transitions in each direction and
identifies which direction has more. To continue, start from the last version
returned in that direction. If the chain ends in a visible withdrawal without
a replacement, the response includes its author, rationale, and date.

## Discovery

| Parameter | Behavior |
| --- | --- |
| `direction` | `subject` or `object`. An omitted value searches both endpoints. |
| `relationship_type` | Exact relationship type. |
| `representation_id` | Exact passage belonging to the addressed artifact. Whole-artifact assertions are outside this filter. |
| `known_through` | Inclusive availability cutoff. |
| `state` | `active` by default. Also accepts `withdrawn` and `all`. |
| `limit` | 1 through 100. The default is 25. |
| `after` | Continue using the previous page's `next_after` UUID with the same filters. |

Records are ordered by relationship UUID for traversal. This ordering is
independent of event order and correction lineage. Archived records show
their withdrawal details and replacement ID when one exists.

## Supplied representations and handoffs

Use `GET /artifacts/{artifact}/representations` for a page of metadata and
`GET /artifacts/{artifact}/representations/{representation}` for the exact
supplied content and its attribution. The collection supports `after`,
`limit`, `representation_type`, `producer_type`, `completeness_status`,
and `origin=local|received`. Received entries identify the handoff and
the Situation that supplied them.

`GET /artifacts/representation-transfers` lists incoming handoffs by default.
Set `direction=outgoing` to see handoffs from the Situation. Optional
`artifact_id`, `representation_id`, `related_situation_id`, and
`recorded_by` narrow either view. To page, use the returned `next_after`
with the same filters. The cursor includes the receiving Situation because
different recipients can use the same transfer ID.

`GET /artifacts/{artifact}/representations/{representation}/transfer-history`
follows documented handoffs back from the requested Situation. The newest
handoff appears first. The result identifies whether additional steps remain
after the first 32. Continue from the source Situation of the last returned
handoff to view those steps.

## External storage references

Use `GET /artifacts/{artifact}/storage-references` for paginated location
declarations, optionally filtered by `storage_type`, `provider`, or latest
`access_status`. Use `GET /artifacts/{artifact}/storage-references/{reference}`
for one exact declaration. Locations are workspace metadata visible through
Situations that contain the artifact.

Append a human access declaration with
`POST /artifacts/{artifact}/storage-references/{reference}/access-events/{event}`.
The body contains `access_status` and an optional `note`. The recorder is the
authenticated writer. An exact replay returns the same event identity and
does not create another Situation revision.

Use `GET .../access-events` for the history, most recent first, or
`GET .../access-events/{event}` for one declaration. The collection accepts
`limit`, `before` from `next_before`, and `access_status`.
Older analysis inputs retain the access state they originally recorded.
