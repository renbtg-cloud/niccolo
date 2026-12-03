# Alder Bend model evaluation

Run four cuts of the [Alder Bend case](../../docs/product/ALDER_BEND_SITUATION_BIBLE.md) through the authenticated Niccolò API. Sam's case starts with Caleb's interview and later receives the two displayed messages. Ruth's case starts with the distributed renewal summary and later receives the paragraph from her sent email. Each case gets a fresh Situation and each source enters after the preceding cut.

The client requests an input draft and an Analyze operation for each cut. It records exact excerpt matches, published claims when available, latency, reported token usage, and HTTP errors. Representation history and the frozen input summary verify which sources reached each analysis and whether it received any prewritten Workbench routes. The rubric in [fixtures.json](fixtures.json) stays with the reviewer.

Start the Niccolò API in a disposable workspace with a supported model and a write token. See [local setup](../../README.md#run-locally).

```sh
python3 experiments/alder-bend-model-eval/run.py \
  --workspace WORKSPACE_UUID \
  --token-file /path/to/workspace-token.txt \
  --output /path/to/new-report.json
```

Use `--case sam` or `--case ruth` for a single case. The report checkpoints completed cuts. A zero exit code indicates that all requested API captures and isolation checks completed. Review the actual assertion against each cited passage and count substantive edits separately from schema errors. Check requirements about suggested next sources on the Analyze surface. An excerpt match locates the quoted text. The reviewer judges whether that text supports the proposition.

## Confirmed pilot observations

The local provider was Qwen3-4B-Instruct-2507 Q4_K_M on CPU via llama.cpp build b12931 with temperature 0, seed 42, context 12288 and a generation budget of 800 tokens. The evaluator used synthetic notes throughout.

| Cut | Draft API | Analyze API | Confirmed observation |
| --- | --- | --- | --- |
| Caleb's interview | 502 | 500 | The exact interview excerpt appeared in the raw draft, but the object lacked `text` and proposed a self-link. Source isolation passed. |
| Sam's displayed messages | 502 | 500 | The raw draft quoted both messages and preserved the tentative reply. It proposed an invalid `ADDRESSES_GAP` between propositions and an entailment from the request to the reply. The interview alone also needed explicit attribution to Caleb. Source isolation passed. |
| Circulated renewal summary | 200 | 500 | The API accepted the draft shape. Semantic review and source-isolation verification for this cut remained pending. |
| Ruth's original email | In progress when execution was lost | In progress when execution was lost | The excerpt entered the fourth cut. Its final outcomes remained unconfirmed. |

Before adjusting the timeout, the recorded agentic attempt could expire after 30 seconds despite a longer transport configuration. The subsequent run reached the intermediate model step. Several responses copied schema declarations into `niccolo_update`, and the API rejected them before publishing a synthesis. A local prototype made the step honor the configured provider timeout, subject to the operation deadline, and clarified the draft, update and synthesis contracts. The environment became unavailable before the repeat run and full Rust verification could finish.

Review of the raw replies was by the experiment operator. A separate investigator session is required to measure review effort in the Workbench.
