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

## Contracts in the runtime

Milestone 1.975 added stage-specific response examples and let the model label new entries with identifiers such as `claim_1` or `gap_original_report`. Niccolò derived UUIDs from the invocation and the label before validation and persistence. References within the response use the same label, so a source link and its claim resolve together. Existing source and human context identifiers still come from the input and remain subject to the existing validation. The recorded provider response retains the model's original labels.

The four-cut check used the same provider settings and isolation checks. The forwarder relayed the responses and recorded usage. The examples and attribution guidance in this run came from Niccolò itself.

An intermediate run with descriptive local identifiers published three syntheses and brought those analyses to human review. In the original-email cut, DeepSeek copied the UUID of an earlier clarification and supplied changed content in the assumptions step. The runtime rejected the conflicting update. In the packet-only cut, the prose requested the original email and left Ruth's own position open. A structured inference still repeated the reported audit recommendation as fact. The next revision clarified which stages could propose new material, made the append-only requirements explicit, and asked for consistent attribution in every claim. The draft contract also gained a concrete relation example with zero-based endpoints and instructions for using source headings as attribution.

The following run published both Sam syntheses. Only the messages cut reached human review. The interview cut's challenge used a category outside the accepted set. The Ruth syntheses contained extra fields nested inside claims, so the runtime rejected them. After the contract showed gaps and clarifications beside claims and specified the fields inside each claim, both Sam cuts and the Ruth email cut reached human review. The raw packet-only synthesis sought the original email and kept the quarry work open. It attributed the summary itself to Ruth and omitted the required coverage note, so it could still not be published.

### Confirmation with required fields and separate source roles

| Cut | Draft HTTP | Analyze HTTP | Synthesis published | Human review reached | Source isolation |
| --- | --- | --- | --- | --- | --- |
| Sam's interview | 200 | 200 | Yes | Yes | Pass |
| Sam's messages | 502 | 500 | No | No | Pass |
| Ruth's packet | 200 | 500 | No | No | Pass |
| Ruth's email | 502 | 200 | Yes | Yes | Pass |

- **Sam's interview.** The synthesis attributed the request to Caleb's account, left Sam's response and the pickup open, and suggested asking Sam.
- **Sam's messages.** The raw synthesis kept "I can try" tentative and left the pickup open. It reused two previously recorded gap UUIDs and attempted to attach those entries to a claim. The recorded entries had no claim link and the runtime rejected the conflicting write.
- **Ruth's packet.** The raw synthesis asked for Ruth's original email and left the quarry work open. It attributed the available statement to a supposed County contract office email, although the fixture supplied an excerpt from the renewal packet. The model omitted the ID of a proposed clarification and the synthesis failed validation. This cut did not meet the attribution criterion.
- **Ruth's email.** The published synthesis separated keeping renewal on the agenda from withholding a recommendation until a completion record exists. It left completion unresolved. The comparison would be clearer if it explicitly said that the packet cites Ruth's email and omits the condition expressed in the supplied paragraph. The separate draft failed because it proposed `PRESUPPOSES` relations starting from propositions.

The confirmation used 26 provider calls and 62,876 reported tokens. Two syntheses were published and reached human review, compared with zero under the original contract. Draft acceptance and readiness for human review measure separate parts of the API. The semantic judgments come from the same held-out rubric and operator review as the preceding runs. Publication and attribution varied across runs.

### Three repetitions on the same runtime contract

Three new rounds used commit `83efdb3`, an unchanged API binary, the same fixture and runner, and the same direct DeepSeek configuration. Each round used a fresh workspace. Each case added its second source only after analyzing its first cut. The relay applied the same settings as the confirmation (thinking disabled, 4096 generated tokens per call, 90-second timeout in Niccolò) and left the runtime's prompt intact. The tested model name was `deepseek-v4-pro`. Fresh workspace and analysis identifiers vary across rounds.

| Cut | Round 1 | Round 2 | Round 3 | Published and ready for review |
| --- | --- | --- | --- | --- |
| Caleb's interview about Sam | Ready | Ready | Synthesis blocked | 2/3 |
| Sam's displayed messages | Ready | Synthesis blocked | Ready | 2/3 |
| Ruth's renewal packet | Ready | Ready | Ready | 3/3 |
| Ruth's email paragraph | Ready | Context assessment blocked | Synthesis blocked | 1/3 |
| **Total** | **4/4** | **2/4** | **2/4** | **8/12** |

The API accepted 11 of 12 investigator-text drafts. The source isolation check passed in all 12 cuts. All 77 provider calls returned HTTP 200 and used 175,628 reported tokens in total. Publication and readiness matched in all 12 cuts.

The step ledger and provider responses show four validation or application failures. In round 2, the model omitted the IDs of two possible clarification outcomes for Ruth's email, and the Sam-messages synthesis added an unsupported `uncertainties` field. The latter reply still interpreted “I can try” as tentative and left the pickup unconfirmed. In round 3, both blocked syntheses reused the UUID of an analysis-level gap and attempted to attach it to a claim. The database confirmed both gaps were already recorded without a claim association.

Operator review considered the published prose and its structured claims together:

- Both published interview syntheses attributed the request to Caleb and left the pickup open. Both published messages syntheses preserved the tentative reply and called for independent confirmation of whether the pickup occurred.
- All three packet-only syntheses attributed the recommendation to the summary, sought Ruth's email and left the quarry work unresolved. The first kept the source roles straight. The second called the investigator the author of the excerpt, conflating the producer of the transcription with authorship of the underlying text. The third described the contract office as the email recipient, a detail the supplied packet does not establish.
- The published email synthesis identified the condition omitted by the packet. It quoted Ruth's directions to keep the renewal on the agenda and withhold her recommendation pending a completion record.

The variation across rounds is observable with a fixed runtime contract. The blocked responses expose operational reliability issues. Unsupported provenance details also appeared in published responses, so publication alone leaves source attribution for human review. These repetitions cover the four existing synthetic cuts.

### Backend-generated proposal identifiers

The runtime assigns IDs to new gaps, questions, question outcomes, source searches, and challenges before the existing typed validation. The ID comes from the recorded invocation and the entry's position within its collection. Outcomes use their parent question as the scope. The same recorded response resolves to the same IDs on replay. A copied ID in a proposal cannot select or replace a stored entry. Claim references and references to stored evidence or context still follow their existing validation. The recorded provider response remains available with its original identifiers.

The model prompts and evaluation fixture stayed fixed. A regression through PostgreSQL supplied a previously recorded analysis-level gap UUID in a new claim-linked proposal and omitted both outcome IDs from a clarification. The original gap retained its identity and scope. The new gap was linked to the claim and both outcomes were recorded under the new question.

An intermediate implementation handled copied and missing IDs while still requiring supplied labels to have recognized prefixes or UUID syntax. It reached review in 11 of 12 cuts. The remaining cut failed during context reasoning when the model used labels such as `assumption_gap_1`. The final implementation makes proposal identity independent of every provider-supplied label.

The final implementation at `e10c7cc` was exercised in three fresh rounds using the same runner, fixture, and direct DeepSeek settings.

| Cut | Round 1 | Round 2 | Round 3 | Before | After |
| --- | --- | --- | --- | --- | --- |
| Caleb's interview about Sam | Synthesis blocked | Ready | Ready | 2/3 | 2/3 |
| Sam's displayed messages | Ready | Ready | Ready | 2/3 | 3/3 |
| Ruth's renewal packet | Ready | Ready | Ready | 3/3 | 3/3 |
| Ruth's email paragraph | Ready | Alternatives check blocked | Ready | 1/3 | 2/3 |
| **Published and ready for review** | **3/4** | **3/4** | **4/4** | **8/12** | **10/12** |

Blocks caused by IDs for **new proposals** went from three to zero. In two published syntheses, the invocation ledger shows that DeepSeek copied an existing gap UUID from its input and tried to attach the proposed gap to a claim. Both writes succeeded with fresh IDs. The regression also covers missing outcome IDs. One remaining analysis contained an unsupported `links` field. The other copied instructional placeholders into its output, including the string `existing human contribution UUID` where a real human context reference would be required.

The API accepted 10 of 12 drafts and the source isolation checks passed in all 12 cuts. All 81 provider calls returned HTTP 200 and used 186,567 reported tokens. The comparison measures readiness on the repeated synthetic fixture. It leaves attribution quality outside this change.

### Declared source roles in the reasoning packet

The representation endpoint accepts optional `source_attribution` lists for `written_by`, `spoken_by`, and `cited_sources`. The existing producer remains distinct. For a human transcription with declared source roles, the frozen packet includes the producer label as `transcribed_by`. These are human declarations about the supplied material. The endpoint and packet preserve older records with no role declarations. A PostgreSQL-backed HTTP test verifies the stored fields, exact replay, rejection of a changed declaration under the same representation ID, and the separation in the frozen analysis packet.

The rerun added these roles and one synthesis instruction about their interpretation. The source passages, labels, neutral goals, available sources per cut, and provider settings stayed fixed. The operator reviewed published prose and claims together. For the Ruth packet, a clean attribution identifies the available material as the packet's summary, treats Ruth's email as a citation within it, and avoids unsupported statements about authorship, audit affiliation, or the email's recipient. A sentence that blurs these layers counts as a problem even when a later sentence clarifies them.

With separated roles at `76a22a4`, all twelve analyses reached human review. Only one of three packet-only syntheses met the attribution criterion, matching the previous three-round baseline. The first described the opening quote as an excerpt attributed to the email, although its claims distinguished the office summary and the citation. The third placed the office statement in the email in the prose while distinguishing the two pieces in the claims. These cross-section discrepancies motivated binding the represented source's label directly to the role metadata and giving the model an explicit reporting-versus-citation example.

The final run at `fe30b35` included `source_attribution.source_label` and repeated all four cuts in three fresh rounds. The recorded model requests confirm the document label and all declared roles in all 12 cuts.

| Cut | Ready before | Ready with roles only | Ready with the source label and citation guidance |
| --- | --- | --- | --- |
| Caleb's interview about Sam | 2/3 | 3/3 | 3/3 |
| Sam's displayed messages | 3/3 | 3/3 | 2/3 |
| Ruth's renewal packet | 3/3 | 3/3 | 3/3 |
| Ruth's email paragraph | 2/3 | 3/3 | 3/3 |
| **Total** | **10/12** | **12/12** | **11/12** |

All three final packet-only syntheses identified the packet as the available piece and explained that it cites Ruth's email. The first kept that distinction throughout. The second said that the information “came from her email,” a phrase that treats the stated source less cautiously than the rest of the synthesis. The third incorrectly said that the citation appeared in the metadata and was absent from the excerpt's text. On the stricter reading of the whole response, **one of three** syntheses kept the distinction clear throughout, the same count as the earlier baseline. In the cut with Ruth's email paragraph, the final syntheses quoted the paragraph separately from the audit recommendation reported by the packet.

The final run accepted nine drafts, passed 12 source isolation checks, and recorded 80 successful provider HTTP responses using 190,299 reported tokens. A Sam-messages analysis failed context assessment because the model added unsupported keys to a gap. These results evaluate publication and source attribution on the existing synthetic cases.

### Availability and scope beside each citation

Synthesis receives bounded `citation_context` beside each citing representation. `cited_label_in_excerpt` records a verbatim string match against the supplied text. `availability_in_cut` uses exact artifact labels and optional human-declared `source_attribution.citation_aliases`. An exact label is a declaration of identity. Ambiguous matches, matches to the citing artifact itself, and truncated packets remain unresolved. A matched excerpt does not establish what the rest of the source says.

The same reference in the renewal packet has no separately identified text in the packet-only cut. In the email cut, the existing paragraph declares an alias matching the reference and is recorded as partial text. The same passages and goals are used in both versions of the experiment. The final version also includes a short `scope_note` beside the citation naming the citing piece and describing what remains open. The synthesis contract supplies the rules that interpret those fields where they apply.

In the first three repetitions, the runtime supplied the citation location and availability as fields. All 12 analyses reached review, with 84 provider calls and 199,323 reported tokens. One of the three packet-only syntheses met the earlier strict attribution criterion. One invented a recommendation by Ruth and a role for her in the contract office, and another called the investigator the author of the summary in the prose despite identifying the transcription correctly in the claims. The status fields made the evidential boundary explicit. They still left the model to preserve that distinction while writing.

With the scope note, **all three packet-only syntheses** met the same attribution criterion in both their prose and claims. Each treated the renewal package as the material reporting the audit recommendation, the email as its cited source, and Ruth's own position as unverified. Neither the earlier anchored baseline nor the run with just the citation fields exceeded one of three on this cut.

| Cut | Ready with source-role guidance | Ready with citation fields | Ready with fields and the scope note |
| --- | --- | --- | --- |
| Caleb's interview about Sam | 3/3 | 3/3 | 2/3 |
| Sam's displayed messages | 2/3 | 3/3 | 1/3 |
| Ruth's renewal packet | 3/3 | 3/3 | 3/3 |
| Ruth's email paragraph | 3/3 | 3/3 | 3/3 |
| **Total** | **11/12** | **12/12** | **9/12** |

In the final run, all six Ruth syntheses received the expected citation context. The cited label was present verbatim in the packet excerpt. The packet-only requests carried `NO_MATCHING_TEXT_SUPPLIED`, and the email requests carried `PARTIAL_TEXT_SUPPLIED`. In the latter requests, the model kept the words from the email paragraph separate from the audit recommendation reported by the packet. All 12 source isolation checks passed. The three blocked Sam analyses failed at alternatives analysis or synthesis. Their requests had no citation annotations.

The final run used **188,116 reported tokens across 80 calls**, compared with **190,299 across 80 calls** in the earlier source-role run. Both totals include generated text and the mix of stages that each round reached. Reconstructing each recorded synthesis request with the old citation instruction and role fields adds a controlled size comparison. The current request was 154 UTF-8 bytes larger for the packet-only cut and 232 bytes larger for the email cut, including the declared alias. These are request bytes. The experiment did not measure the isolated token charge of the change.

### Site visit after Ruth's email

Two fresh Ruth runs added the site visit register after the packet and email. Both used runtime `f03ca65`, direct DeepSeek V4 Pro, thinking disabled, temperature zero and a 16,384-token output limit per call. The inquiry goal stayed fixed and the reviewer rubric remained outside the requests. Source isolation passed for all six cuts. Both packet analyses and both email analyses reached human review.

The inspection synthesis was blocked in both runs. Each raw response proposed seven passage links. Six matched literally and one joined separate lines of the site visit register with spaces, so the runtime rejected the artifact. Both responses read the completed status as applying to the visit and quoted the certificate line. The first also speculated that the work might be near completion. The second left work completion and signature open but prioritized the full email ahead of the closeout record. No inspection synthesis reached the review screen. Repairing the citation would still leave the reviewer to remove the first response's speculation or sharpen the second response's next-source priority. Human review time was not measured.

### Recovering quotes from the visit register

The backend now resolves a uniquely matching passage after collapsing whitespace, then records the literal text and byte offsets from the original representation. A proposed quote with changed words or multiple matches is shown as pending verification. Both captured inspection replies reached the human review gate when replayed offline. Each had seven verified passage links and no pending citations. The first reply still contained its original speculation about the work being near completion.

The first live run with explicit status scope identified the completed visit and left the work's completion open. The inspection synthesis was blocked because DeepSeek mistyped the representation UUID in both links to the register. The synthesis request now provides short source keys that the runtime maps to the supplied representations before validating the links.

In the live repeat with short source keys, all three Ruth cuts reached human review. The inspection cut published five claims with six literal passage links and no pending citations. The model used the short keys and again flattened the register's layout. The runtime restored the four original lines. The synthesis kept the completed visit, certificate sent for signature, and unresolved completion of the work separate. It proposed the signed certificate or another completion record. Operator review would narrow the statement that Ruth had not yet made a recommendation to what her supplied excerpt says and check whether the eventual completion record satisfies her condition. No human review time was measured.
