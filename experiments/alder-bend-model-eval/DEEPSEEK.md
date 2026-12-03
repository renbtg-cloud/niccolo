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

| Cut | Draft HTTP | Analyze HTTP | Synthesis published | Outcome |
| --- | --- | --- | --- | --- |
| Sam's interview | 200 | 500 | No | The raw synthesis attributes the interview to Caleb and suggests obtaining the message or interviewing Sam. Two claim identifiers had 11 hexadecimal characters in their last UUID segment and failed validation. |
| Sam's messages | 502 | 200 | Yes | The operation reached human review. The synthesis quotes the request and tentative reply, leaves the actual pickup open and suggests checking the exit with independent sources. |
| Ruth's packet | 200 | 200 | Yes | The operation reached human review. The prose identifies the packet and leaves quarry work unresolved. A structured inference nevertheless treats the unseen email as support for renewal. It needs explicit attribution to the packet and a request for the original email. |
| Ruth's email | 502 | 500 | Yes | The synthesis quotes Ruth's condition and keeps completion unresolved. It needs to say explicitly that the packet attributes an endorsement to an email that withholds it. A malformed identifier in the later challenge prevented the operation from reaching human review. |

Source isolation passed for all four cuts again. Three syntheses were published and two operations reached human review. Two draft responses passed API validation; one contained two direct source-body matches across five objects, and the other contained one across four objects. The other objects located metadata in the investigator note. Quotation matches and schema acceptance leave attribution and relevance for review.

The provider reported 25,252 tokens across 14 calls for the existing contract and 66,992 across 27 calls for the explicit examples. The initial thinking-mode call reported 4,664 tokens. These totals are provider usage from recorded responses. Editing judgments are from the experiment operator. No independent investigator session was conducted.

An example of a useful result is the Sam-messages synthesis. The Ruth-packet synthesis illustrates the remaining semantic risk even after successful publication. The test also exposes a separate interface problem: model-generated UUIDs can block publication or a later challenge after a useful answer has already been drafted.
