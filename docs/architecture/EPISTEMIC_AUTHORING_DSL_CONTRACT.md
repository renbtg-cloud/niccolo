# Epistemic authoring and DSL-first contract (version 0.0.1)

**Status:** approved product and architecture direction for the complete epistemological model in version 0.0.1 (pre-MVP). This contract defines a target, not a claim that the DSL, compiler or complete authoring surface already exist. It supersedes any earlier decision that placed automatic interpretation of an investigator's free text in the restricted MVP.

The [epistemological model](../product/EPISTEMOLOGICAL_MODEL_AND_CAPABILITIES.md) is the product's foundation. The graph, canonical domain operations, deterministic reasoning and persistent abstractions must be independently useful to an investigator even when no LLM is connected. The conversation interface is not the foundation.

## 1. Explicit human authoring; ordinary text is reference material

In version 0.0.1 the investigator authors the epistemological model directly. Two complementary interaction styles are intended:

- A graphical or form-based Workbench for creating, inspecting and revising explicit epistemological objects, relationships and grounding structures.
- A compact, readable **domain-specific language (DSL)** for those who prefer to write structured statements and changes rather than drag nodes, draw edges or repeatedly fill forms. The DSL should be practical for frequent professional use; do not turn it into an unnecessarily verbose serialization format.

A sentence or passage entered in ordinary language is retained as attributable reference material. The system must not infer its epistemological classification, fill typed fields, identify implicit relations, or generate or update epistemological objects from it, **even when the sentence appears simple**. The investigator can select an explicit abstraction and write free text inside its descriptive fields, or explicitly connect a reference passage to an abstraction; that is human-authored structure, not automatic semantic interpretation. A passage may remain unstructured or only partially formalized.

The graphical editor and the DSL must operate against the same canonical domain contracts and persistent model. They are complementary authoring surfaces, not two epistemologies. Neither requires an LLM. Deterministic reasoning consumes the explicitly authored abstractions, not the unparsed natural-language notes.

## 2. The DSL is a formal language, not natural language

The DSL is intended to compile to canonical, typed epistemic operations on the existing graph. Its design must accommodate the complete approved model, including object identity and revision, attributed and recursively nested epistemic states, scope, uncertainty, explicit alternatives, dependency and relationship families, evidence and provenance, and human decisions. It must allow incremental authoring and revision rather than require re-entering the entire Situation.

Syntax and grammar are intentionally not fixed by this contract. Evaluate candidate syntax against real investigator tasks and the complete model before adopting it. Short, readable declarations and relationships, reusable identifiers and convenient incremental operations are preferable to a mechanical dump of internal database fields. Not every possible distinction needs to be filled on every declaration; absence of knowledge is legitimate.

Compilation is deterministic. Parsing, name resolution, type and reference checks, and canonical domain validation must identify errors and unresolved choices without silently inventing values or inferring missing propositions. A syntactically accepted declaration is not proof that its claim is true. The compiler validates its formal meaning and admissible operations, not factual reality.

Compilation should produce a reviewable change set before applying it. Applying an explicitly authored change must respect existing Situation isolation, authorization, identity, history and transaction boundaries, preserve earlier revisions, and avoid partial application when a change set fails validation. A graph change is not implied permission to perform an external action.

The implementation can use a shared typed intermediate representation internally. The exact internal AST/IR, grammar, editor synchronization mechanism, and degree of round-trip text reconstruction are engineering decisions to be validated, not prerequisites for choosing the product direction. The semantic equivalence of graphical and DSL authoring is the invariant.

## 3. Source and compilation provenance

Keep distinctions among:

- The investigator's exact reference text and relevant passage or locator, with its author and revision.
- The human-authored DSL and its revision, or equivalent explicit graphical operations.
- The typed operations produced by deterministic compilation and their resulting persistent object/relation identities and revisions.
- The explicit links between a generated or revised object, relation, or material field and the relevant authored statement or reference passage, at the finest useful granularity.

Source links must be explicitly supplied or reviewed by the human in 0.0.1; the compiler does not infer that a passage supports a proposition merely because it is attached as a reference. The original wording remains available for later examination. Explicit vs inferred content, attribution, uncertainty and nested scope must not be lost during compilation or revision. The graph may preserve links to individual portions of the text rather than require a whole-note citation for every object.

## 4. Development order and test gates

1. Complete and validate the epistemological model and its deterministic operations, independently of LLMs.
2. Make structured manual authoring useful in the Workbench. Design the DSL against the same abstractions and canonical operations; graphical and textual authoring can evolve together as technically appropriate.
3. Build the DSL parser/compiler and test it thoroughly. Exercise actual authoring tasks and adversarial cases: malformed and ambiguous syntax, identities and references, nested attribution and scope, explicit missing fields, hypothetical vs actual-world claims, causal vs epistemic relations, multiple grounding routes, selective revision, authorization and rejection without partial writes. Equivalent graphical and DSL operations must have equivalent semantic effects. Test both successful and failing incremental revisions and preservation of provenance. Usability matters as much as expressive coverage.
4. **Only once the DSL and deterministic compiler are well tested**, begin experiments in automatic interpretation of ordinary-language investigator input. This is not part of the current 0.0.1 authoring path. Do not use a simpler sentence-to-objects LLM shortcut in the meantime; it would undermine the architecture and complicate validation.

This ordering separates errors in natural-language interpretation from DSL syntax/semantics and from the correctness of the epistemological engine. The core model must not be distorted to accommodate current LLM limitations.

## 5. Later: LLM as a natural-language-to-DSL translator

The later architecture is:

```text
Original investigator text / reference passage
    -> LLM interpretation and candidate DSL
    -> deterministic DSL parsing and validation
    -> inspectable typed change set
    -> explicit human review/adoption
    -> persistent epistemological abstractions and relations
```

The LLM produces **candidate DSL, not persistent objects, database mutations or privileged graph operations**. The same tested compiler used for human-authored DSL is the path to canonical abstractions. Model output never bypasses that compiler or the existing domain, provenance, authorization and review contracts.

A future translator may decompose a sentence recursively, preserve the original wording and qualifying expressions, identify possible scopes and alternative interpretations, and cite exact text spans. For example, "I think Pedro lied because he knew João would not believe the true version" contains potentially nested attribution, causal explanation, unprovided content and a claimed epistemic state. The translator must not silently replace "I think" with "I suspect", or "knew" with either established knowledge or mere expectation. Partial formalization and multiple explicit candidate readings are preferable to unjustified semantic completion. How the translator decomposes text (one pass, successive transformations, a compositional representation, or another tested method) remains an open engineering and evaluation question.

The model-generated DSL, model identity, reference passages, qualifications and human revisions should be preserved as a separate attributable proposal. Invalid DSL, unresolved mappings or unacceptable interpretations must not become persistent epistemological abstractions automatically. The investigator can inspect, correct, reject or accept a proposal; acceptance is an observable authoring/review action, not proof of truth or understanding. Model agreement is not independent evidence.

A regression corpus of original sentences, human-authored DSL, expected canonical abstractions and qualified source links can evaluate competing translation techniques. The compiler provides an independent, deterministic check of formal validity; it cannot by itself establish the semantic faithfulness of a translation, which requires evaluation and review.

## 6. Scope clarification

Existing experimental or historical model-draft/prose paths in the repository may demonstrate earlier approaches. Their existence does not make them part of the new version 0.0.1 authoring target. This is a normative direction change, not a claim that those implementations were already removed. Future model-assisted reasoning, language generation, artifact observation and conversational interaction are separate from the dependency-free epistemological engine and require their own applicable boundary and verification.

**The epistemological engine first; explicit authorship and a tested DSL compiler second; ordinary-language-to-DSL interpretation only afterwards.**
