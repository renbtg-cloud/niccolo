# Alder Bend pilot with DeepSeek V4 Pro

The experiment used the four [Alder Bend cuts](fixtures.json) against a fresh workspace through the authenticated Niccolò API. The rubric was held outside the model request. The run used `deepseek-v4-pro` via the DeepSeek API, with a 90-second provider timeout and up to 4096 generated tokens per call. A loopback forwarder used the workspace's HTTPS route and recorded response content and reported token usage. The API validated all responses as usual.

The check with the provider's default thinking setting reached the generation cap on the first draft. All 4096 completion tokens were reported as reasoning tokens and the visible answer was empty. The two four-cut runs used thinking disabled.

## Existing response contract

| Cut | Draft HTTP | Analyze HTTP | First failed Analyze step | Source isolation |
| --- | --- | --- | --- | --- |
| Sam's interview | 502 | 500 | ASSESS_CONTEXT | Pass |
| Sam's messages | 502 | 500 | ASSESS_CONTEXT | Pass |
| Ruth's packet | 502 | 500 | CHECK_ASSUMPTIONS | Pass |
| Ruth's email | 200 | 500 | CHECK_ASSUMPTIONS | Pass |

All 14 provider requests for the four cuts returned HTTP 200. The application rejected intermediate objects with unsupported keys. The first Sam update offered relevant next sources and used free-form `gap` and `possible_actions` fields where the API expects a gap UUID and `description`. The Ruth cuts passed context assessment and failed when the model supplied unsupported shapes in the assumptions step. No synthesis became available.

The accepted Ruth-email draft contained both quotations. It promoted six source headings, attribution labels or scope notes to standalone propositions and failed to articulate the omission. It needs an attributed statement about what the packet says, an accurate statement of Ruth's condition and a comparison of those two statements. Exact quotations and valid fields are useful checks with a separate semantic review.

## Second run with more explicit output examples

The diagnostic rerun adds examples of the fields and link types the API already accepts. The fixture, goals, validation rules, provider, thinking setting, time limit and token cap are held fixed. The experiment adds no case answers to the request.
