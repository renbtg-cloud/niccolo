# Alder Bend pilot with Qwen 4B

This run used the four cuts and reviewer criteria in [fixtures.json](fixtures.json). Each request was sent through the authenticated Niccolò API using synthetic evidence in a disposable PostgreSQL workspace.

| Setting | Value |
| --- | --- |
| Model | Qwen3-4B-Instruct-2507 Q4_K_M |
| Model SHA-256 | `2fde00ce69dd4899c70d020845e2638353015bba0fdf161b3eb965f2bca4464e` |
| Runtime | llama.cpp CPU, build b12931 at cdaf1d9e8 |
| Sampling | Temperature 0, seed 42, context 12288, at most 800 generated tokens per call |
| Review | API validation and operator review of published or captured raw replies |

## Initial behavior

The first attempt exposed a 30-second limit in the agentic runtime even though the model transport was configured for a higher limit. The runtime now applies the configured provider timeout, still bounded by the operation deadline.

With that timeout correction in place and the original response contracts, source isolation passed in all four cuts. One draft passed API validation. All four Analyze operations returned HTTP 500 and produced no published synthesis. Several intermediate replies copied contract declarations into `niccolo_update`, where the API expects investigation data.

| Cut | Draft HTTP status | What the raw or accepted draft showed |
| --- | --- | --- |
| Caleb's interview | 502 | It copied an exact quotation but omitted the proposition text and proposed a self-link. |
| Sam's messages | 502 | It retained the tentative reply and quoted both lines. It treated the attributed interview as direct fact, linked the request to the reply as entailment, and used `ADDRESSES_GAP` between propositions. |
| Circulated renewal summary | 200 | Three of four objects reproduced the source heading, attribution or scope as standalone propositions. The remaining object repeated the packet's claim without saying that the packet was making it. |
| Ruth's original email | 502 | It quoted the paragraph but converted Ruth's condition into a question. It proposed that the email supported the audit recommendation attributed to her in the packet. |

The repeat uses the same fixtures after clarifying the draft, intermediate update and synthesis contracts.

## Repeat with clarified contracts

Both Sam cuts passed the source isolation check and reached synthesis. Their raw answers could be inspected after the API rejected them. They reached the 800-token cap before the JSON closed and tried to cite Workbench identifiers absent from the input.

| Cut | Draft HTTP status | Analyze HTTP status | Operator review of the raw response |
| --- | --- | --- | --- |
| Caleb's interview | 502 | 500 | The analysis attributes the account to Caleb and identifies the message as useful next evidence. It should treat the request as a lead and keep the actual meeting open. The draft still contains a self-link and lacks its explanation. |
| Sam's messages | 502 | 500 | The draft preserves the tentative reply. The synthesis should include that reply explicitly and distinguish Caleb's earlier account from the copy shown by Sam. It leaves the actual pickup unresolved and suggests interviewing Sam. |
| Circulated renewal summary | 502 | 500 | The draft still treated packet metadata as propositions and omitted required relationship explanations. The analysis reached synthesis, which timed out before providing an answer. |
| Ruth's original email | 504 | 500 | The draft timed out. Analyze failed during source inspection after approximately 90 seconds, before generating a synthesis. Use the initial raw draft to inspect how this model treated Ruth's condition. |

The repeat verified source isolation in all four cuts. Three reached synthesis and zero published an analysis. Zero of four draft calls passed validation in the repeat. The clarified contracts remain in the [experiment checkpoint](https://github.com/renbtg-cloud/niccolo/commit/b3a6d16d942e2857e584b9ac4b2c5b52b5870ec1). The evaluator and the timeout correction are the reusable changes from this pilot.

The raw Sam replies identify suitable next sources and still require edits to the strength and attribution of their assertions. The raw Ruth email draft illustrates why verbatim quotes alone are insufficient: it represented a stated condition as a question and then treated the email as support for the packet's recommendation. This pilot measured API acceptance and inspected selected raw responses. It provides no observed estimate of a separate investigator's editing time.
