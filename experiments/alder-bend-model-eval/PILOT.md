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
