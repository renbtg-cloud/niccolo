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
