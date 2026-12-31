# Investigator-assisted MVP

**Current target: version 0.0.1 (pre-MVP), complete epistemological model.** The [epistemic authoring and DSL-first contract](EPISTEMIC_AUTHORING_DSL_CONTRACT.md) supersedes the earlier assisted-pilot decision that allowed language-model drafting from investigator notes. The [external artifact contract](NICCOLO_MVP_EXTERNAL_ARTIFACTS_AND_PARALLEL_OBSERVATION_CONTRACT.md) continues to govern source files and their locators.

## Investigator workflow

1. The investigator authors canonical epistemological objects and relationships explicitly using the graphical/form-based Workbench or the intended readable DSL. Ordinary-language notes and source passages may be retained and explicitly associated as reference material, but the product does not interpret them automatically, not even simple sentences. Both authoring surfaces use the same canonical operations without an LLM.
2. The system validates explicit input, distinguishes what a source says from what the investigator asserts, and computes structural consequences, grounded routes, contradictions, impacted conclusions and available questions over the authored graph. A question, hypothesis, scenario or assumption is not an observation.
3. The investigator can revise a claim or assessment, challenge or retract material, inspect affected and remaining support paths, and keep earlier analyses tied to what was available then. History, attribution, exact source references, and qualifications survive.

The DSL should be concise enough for repetitive professional work; the syntax is not yet fixed. The deterministic compiler must validate and compile authored DSL into inspectable typed operations, which apply to persistent abstractions through the normal authorization and review contracts. Semantic authoring and the reasoning engine must be usable without any model configured.

## Later natural-language interpretation

**Do not use a language model to interpret investigator free text in the 0.0.1 authoring path.** First complete and thoroughly test the DSL, compiler, domain operations and provenance. Only afterwards evaluate a language model that translates ordinary text into candidate DSL. That same deterministic compiler turns the reviewed DSL into canonical changes and persistent abstractions; the LLM never writes the graph directly. Preserve the exact reference text and relevant spans, model proposal, qualifications, human revision and resulting identities. A model proposal is not a factual assertion or independently corroborating evidence.

Earlier experimental graph-draft, model-description, and what-if/question-suggestion implementations may remain in the repository pending reconciliation; they are not dependencies of the intended 0.0.1 authoring workflow. Later model integration can retain explicitly configured local/remote providers, attributable model contributions, bounded scoped access, independent review and the rule that agreement among models adds no evidentiary support. The existing deployment and confidentiality restrictions remain applicable.

## Pilot readiness

Validate with a synthetic or explicitly authorized case and no LLM configured. Ask the tester to author a qualified statement manually, link a source passage, register a hypothesis and a relationship, inspect explicit grounding, revise a premise, and review the resulting impact and audit trail. Repeat meaningful operations using the intended DSL and compare the canonical semantics, not just rendered appearance. Include invalid inputs, scope/authorization failures, partial formalization, and review of prior revisions. Record friction and whether textual authoring is meaningfully faster than repeated graphical controls. The DSL and complete model are scope targets, not claims of present implementation.
