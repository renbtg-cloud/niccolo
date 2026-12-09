# Alder Bend model evaluation

The experiment measures how a configured model handles two early parts of the [Alder Bend case](../../docs/product/ALDER_BEND_SITUATION_BIBLE.md). The five cuts cover Caleb's interview, Sam's displayed messages, the circulated renewal summary, a paragraph from Ruth's email, and the quarry site visit register. Each case uses a fresh Situation and adds one source at each cut.

The client uses the normal authenticated API:

- **Draft from investigator text** receives the accumulated excerpts with their attribution and scope. The report records which supplied passages contain the model's exact citations. Reviewers judge whether each passage supports the proposition and retains its qualifications.
- **Analyze** receives the neutral inquiry goal and the Situation's accumulated external artifact representations. The next attempt names the prior analysis when its frozen base exists. The client records published prose and claims, elapsed time, available token usage and API failures.
- **Representation history** and the frozen input summary verify the exact set of sources for each analysis and the absence of pre-written Workbench support routes. The criteria in [fixtures.json](fixtures.json) stay with the reviewer. The API requests are assembled only from the case focus, goal and available source material.

Use a disposable workspace on the local API with a write token. Configure an OpenAI-compatible model and start the API as described in the [repository setup](../../README.md#run-locally). With the API already running:

```sh
python3 experiments/alder-bend-model-eval/run.py \
  --workspace WORKSPACE_UUID \
  --token-file /path/to/workspace-token.txt \
  --output /path/to/new-report.json
```

Use `--case sam` or `--case ruth` to repeat one case in isolation. Each run creates new Situations in that workspace. The report captures synthetic excerpts, trace identifiers and HTTP failures as each cut completes. A cut can publish a synthesis and then fail at a later step. The report records synthesis publication and readiness for human review as separate observations. A zero exit code requires source isolation, a captured draft and a published synthesis at a successful operation or human review step for every requested cut.

## Review

For each available draft or published analysis, mark the applicable criteria as met, partial or missed and record the exact text that justifies the rating. The draft endpoint extracts what was supplied, so apply criteria about next investigative steps to Analyze. Rate a rejected output as unavailable on that surface. If the provider's raw reply was independently captured, keep observations about that reply attributable to the provider and identify that the API rejected it.

Count a change in what the response asserts, omits or cites as one substantive edit. Consolidate several rubric misses when one edit would correct them. Track output-shape problems separately. Cite the changed statements so another reviewer can reassess the counts. A review by the experiment operator estimates edits. Participant effort requires an observed session.

See the [Qwen 4B pilot](PILOT.md) for the measured outcomes and the behavior that led to the configured timeout correction.
See the [DeepSeek V4 Pro comparison](DEEPSEEK.md) for the baseline and the run with explicit response examples.
See the [air-gapped model test plan](MODELOS_AIR_GAPPED.md) for the local profiles, run order, target hardware, and first Qwen4 observations.
See the [workflow evaluation reading guide](GUIA_DE_LEITURA_DA_BATERIA.md) for how the Niccolò test checks each result and how to reproduce the published counts from the audits.
