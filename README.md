# Niccolò

**A thinking companion for complex human situations.**

Niccolò helps people examine situations where the evidence is fragmented, accounts disagree, intentions are uncertain, and a premature answer would be less useful than a better question. The restricted MVP brings human-supplied context, external-artifact references, attributed representations, competing interpretations, and possible next actions into one inspectable line of inquiry.

Its epistemological foundation accounts for deliberate deception, honest error, competing human perspectives, the origins of information, and the integrity of the investigation itself. The complete model is the scope of version 0.0.1 (pre-MVP), described below.

**The epistemological engine comes first.** Version 0.0.1 is an expert-authoring workbench with deterministic reasoning and no dependence on an LLM to interpret investigator input. See [Authoring and DSL-first contract](docs/architecture/EPISTEMIC_AUTHORING_DSL_CONTRACT.md).

Its purpose is to **strengthen human judgment, not replace it**. The person defines what matters, contributes context at any moment, challenges the system's interpretations, and retains authority over consequential decisions and actions.

Niccolò is developed by Cambrian Radiation Computing. This repository contains its Rust/PostgreSQL core, local HTTP API, first-party web interface, tests, and design/validation documents.

## What Niccolò does

A **Situation** is the working space for a human question or project. A Situation can combine multiple records and evolving human context without flattening uncertainty into a single authoritative story.

| Capability | How it serves the person |
| --- | --- |
| **Reference external artifacts** | Record that an email, export, document, image, audio file, video, or physical object exists elsewhere without uploading, opening, or parsing it. Preserve declared identity, location, scope, attribution, and limitations. |
| **Separate evidence from interpretation** | Distinguish a source quotation, a person's reported belief, an inference, a human-authored hypothetical scenario, and a question worth investigating. |
| **Reason across relationships** | Compare claims, people, events, timelines, and potentially conflicting accounts without automatically declaring one of them true. |
| **Discover useful questions** | Propose a small number of promising investigative leads and explain what missing information could change the analysis. |
| **Examine human-authored alternatives** | Let the investigator record competing hypotheses, assumptions, and what-if scenarios, then expose their explicit consequences, tensions, gaps, and reasons to revise a conclusion. Niccolò does not invent the hypotheses. |
| **Work with changing context** | Let the human correct an attribution, retract a premise, add an artifact reference or representation, challenge a hypothesis, or change priorities; keep the analysis history intelligible. |
| **Plan without commandeering** | Organize bounded investigation steps, note dependencies and stop conditions, and pause at decisions requiring the human. |
| **Remember the reasoning trail** | Preserve provenance, frozen input revisions, feedback, and the differences between earlier and later analyses. |

These are **product capabilities and directions**, not a promise that every interaction in the table is fully available in the current interface. The implementation and intended coverage are distinguished below.

## Epistemological model — complete scope of version 0.0.1

**Niccolò is built around an explicit epistemology for the real world.** The complete model below is the product scope of version **0.0.1 (pre-MVP)**, not merely a collection of later enhancements. It is the semantic foundation for discussions with investigators and other prospective users. The implementation-status section of this README describes the repository's current executable coverage separately.

Reality reaches an investigator through people, records, artifacts, institutions, interpretations and processes that can all be incomplete, dependent, contested or manipulated. Niccolò does not assume a clean corpus or an honest narrator. It represents not only what may have happened, but how information reached an observer, what different actors may know and believe, how conclusions depend on their grounds, and how the investigation itself may be influenced or compromised.

An authority can make a decision; it cannot determine reality. **An honest person may transmit a lie, an untrusted person may tell the truth, and a perfectly authentic document may contain false assertions.** Neither possession of information nor authority over others confers knowledge, and the most plausible explanation available today is not necessarily true.

The complete conceptual reference is [An Epistemology for the Real World](docs/product/EPISTEMOLOGICAL_MODEL_AND_CAPABILITIES.md) ([PDF edition](docs/product/EPISTEMOLOGICAL_MODEL_AND_CAPABILITIES.pdf)). It includes the model's semantic reference, relationship contracts, adversarial cases and research foundations. For the latest authoring sequence, the Markdown and [DSL-first contract](docs/architecture/EPISTEMIC_AUTHORING_DSL_CONTRACT.md) supersede any earlier description in the conceptual PDF. The overview here describes all its major domains and their essential interactions.

### The investigable universe: information, identity, time and provenance

Niccolò's universe is informational, including when the subject is physical evidence. It represents people, organizations, informal groups, roles, pseudonyms, software actors, events, actions and outcomes; documents, communications, recordings, observations and descriptions of physical objects; propositions, occurrences and qualified relationships. It does not claim direct access to an external event merely because information about it was supplied.

A **proposition** is not the **occurrence of asserting it**. Three witnesses may express the same proposition in three distinct communicative acts with different audiences, wording, dates, qualifications, grounds and motives. Two accounts may descend from one rumor; a third may originate independently. Semantic agreement is not independent corroboration. An authentic artifact can assert something false; a forgery may be evidence of an attempt at deception. Origin, identity, authenticity, integrity, custody, accessibility, representation, interpretation and evidentiary force are distinct.

Epistemically significant objects have durable identity across analyses. Object identity, revision identity and historical occurrence identity are separate. Aliases, disputed identity, similarity, merging and splitting are investigable and reversible; consolidation must preserve original references and genealogy. Correcting a representation is not necessarily changing the proposition, and retracting an assertion does not erase the fact that it occurred.

Time is an epistemic dimension: event time, recording time, information availability, exposure or actual access by each actor, perception or understanding, acquisition by Niccolò, formation of interpretations, assessments and later revisions need not coincide. Reconstructing what was reasonably knowable at an earlier decision is different from reconstructing the event today. Later knowledge must not contaminate the earlier view.

**Provenance and grounding answer different questions.** Provenance traces acquisition, extraction, derivation, transformation, transmission, and human or computational processing; grounding explains why a conclusion is supported, challenged or dependent on a particular input. Copies, summaries, quotations and transformations can have common origins. Cycles in dissemination are possible, but circular corroboration must not manufacture independent evidence.

### Directed investigation: questions, gaps and discriminating information

Investigation is an evolving process, not a pipeline with a predetermined conclusion. An unknown is an epistemic state; an InformationGap is a contextual absence of relevant information; a Question formulates an investigative problem; a QuestionAct is the historical occurrence of asking it; a Response records what was communicated, including refusal, uncertainty or silence. A response is not necessarily an answer to the real question, much less proof. Answers, support, contestation, practical resolution and investigation closure remain different states.

Relevance, answerability, uncertainty and **discriminatory power** are separate assessments. A useful lead is one whose potential answers would distinguish live explanations, perhaps more effectively than a large collection of additional material. An explicitly recorded investigative purpose, coverage, access, authorization, cost, time, urgency, risk of contamination and resource budget inform the next step. No evidence found, unavailable evidence, uncollected evidence, unexamined evidence and evidence of absence must not be confused.

Questions can contain hidden premises: asking why someone lied already presupposes a falsehood and intentional deception. The model keeps the question, its premises and their contestability distinct. Asking is also an intervention: it may change attention, recollection, fear, trust or actor behavior. Strategic questions and differentiated disclosures, including canary information, are representable as attributed acts subject to the same review as other interventions; their occurrence or observed downstream effects do not establish intent or causality by themselves.

Investigation may legitimately stop while uncertainty remains, for example when further information would not affect the decision, the inquiry is unauthorized, or the cost or risk becomes prohibitive. A recorded stopping decision is not epistemic resolution. Unexamined alternatives and the rationale for reopening remain visible.

### Reasoning, disagreement and selective revision

Niccolò distinguishes what was provided from its possible meaning, what is assumed from what is observed, and what follows from a particular argument from what is established about reality:

- **Interpretation:** possible semantic or pragmatic meaning, including reference, scope, modality, language and contextual ambiguity. The original expression, interpreter, confirmation state, rationale and revision history survive; confirmation of intended meaning is not confirmation of truth.
- **Hypothesis:** a possible explanation explicitly authored by the investigator. Hypotheses may overlap, coexist, refine or depend on one another; they need be neither mutually exclusive nor exhaustive.
- **Premise and PremiseAdoption:** a proposition taken as a starting point for a specified reason, purpose or scenario. Adoption is attributable and conditional, not a declaration of truth.
- **Scenario:** a coherent what-if context with its own assumptions, whose consequences cannot silently become actual-world findings.
- **Inference and Argument:** inspectable reasoning artifacts with inputs, methods, applicability conditions, subarguments, counterarguments and defeaters. The model does not claim access to an LLM's unexposed internal reasoning.
- **Challenge, Refutation and Assessment:** contest a claim, premise, interpretation, relationship, inference or finding; evaluate a specific dimension (including relevance, credibility, independence, expertise, confidence, applicability, feasibility, vulnerability or integrity) with an assessor, rationale, scope and time.
- **Finding:** an attributable result within a defined scope, potentially partial, conditional, contested, inconclusive, adopted, superseded or rejected. It can become a premise elsewhere, be challenged or be investigated in its own right without losing its original grounding.

Grounding is directional and qualified, not a numerical vote among statements. Support, opposition, challenges and counterevidence remain separately visible. Jointly necessary inputs, independently sufficient alternatives, complementary material, conditional routes and aspect-specific dependencies have different effects. Support does not automatically propagate transitively, and reachability does not imply sufficient evidence. Apparent contradictions may dissolve when identity, scope, modality, time or meaning are clarified.

**Selective revision is essential.** If a witness admits a lie, an artifact is compromised, a premise is withdrawn or an identity is corrected, the system traces the affected routes and downstream conclusions, preserving unaffected and independently grounded material. An honest part of a dishonest witness's account may retain independent support. The investigator can see what was believed, by whom, when, on what grounds, what changed and why. Revision is itself revisable; dissent, retractions, supersession and past analyses remain attributable rather than overwritten. Legal erasure and controlled redaction can remove protected content without pretending that the corresponding epistemic history never mattered.

### Human epistemic states, agency, power and pervasive deception

**Human knowledge is not a Boolean property.** Information availability, opportunity for exposure, actual exposure, access, perception, attention, examination, partial or mistaken comprehension, retention, recall, suspicion, inclination, doubt, belief, disbelief, suspended judgment, claimed knowledge, perceived knowledge, attributed knowledge and evidentially supported knowledge represent different things. Expertise does not imply awareness of a specific fact. Interest, curiosity, indifference and knowledge aversion can be persistent dispositions or situational reactions; actors can investigate, defer, disregard, avoid knowing, delegate, reconsider or challenge.

Higher-order epistemic relationships are fundamental. A person may believe something, believe that another person believes it, or act on a belief about what a third person thinks someone knows. These are recursively representable as attributed MetaEpistemicState relationships, without a privileged maximum nesting depth in the model. Their content does not become true by nesting or by another actor's belief, and uncertainty at one level cannot be erased at the next.

**Pervasive deception is a foundational design principle, not a lie-detection feature.** Deception can operate through evidence, claims, testimony, provenance, interpretations, questions, priorities, summaries, findings, recommendations and the very process investigating it. Niccolò does not presume that contradiction proves lying, that a demeanor reveals dishonesty, or that a model can diagnose an actor's intentions.

- Falsity, mistake, misunderstanding, incomplete memory, omission and intentional deception are distinct. A true sentence can be selected or framed to induce a false impression, and a false statement may be sincere.
- A deceptive intention, attempt, means, target, intended effect, actual effect and perceived success are separate investigable abstractions. Omissions, selection, framing, ordering, timing, aggregation, selective precision, strategic ambiguity and decontextualization can matter even if every literal sentence is true.
- Transmission can be inadvertent, negligent, trusting, partially aware or consciously cooperative. An apparent leak may instead be independent discovery; an apparent lie may be an honest memory error.
- Self-deception, rationalization, motivated interpretation, selective attention, protection of ego or identity, and avoidance of threatening information are contestable hypotheses, not clinical diagnoses.
- Deception can be recursive: an actor can misrepresent another actor's knowledge or motives, a deceptive account can be reported sincerely, an investigation can be deliberately steered, and an accusation of deception can itself be deceptive.

Human dynamics go far beyond sincerity. **EpistemicTrust** is directed, scoped and multidimensional: competence, truthfulness, confidentiality, judgment, loyalty and procedural reliability are different grounds for trust. **EpistemicReputation** is others' assessment, not a certificate of truth. Loyalty can be personal, professional, institutional, ideological, economic or affective, and is not obedience, submission, cooperation or agreement. Ego protection concerns personal self-image and status; identity protection may involve group membership, profession or institutional identity. Neither establishes a motive automatically.

**EpistemicInfluence** concerns effects on another person's attention, belief, curiosity, trust, interpretation or priorities; capacity, act, target, intended effect, actual effect and perceived success are distinct. **EpistemicPower** concerns the ability to shape another's informational environment. **EpistemicAsymmetry** concerns differences in information, access, understanding, meta-knowledge and influence. None necessarily follows from formal rank.

Human and institutional agency connects these states to action. Goal, intention, plan, decision, authorization, execution and outcome are distinct. Causal contribution, necessary or sufficient conditions, enabling, prevention and joint causation do not establish intent, guilt, responsibility or accountability. Authority, delegation, responsibility, obligation, norms, policies and commitments have their own scope, validity, applicability, perceived legitimacy and actual compliance.

Cooperation, explicit or tacit coordination, collusion and independent convergence differ: similar behavior does not prove a secret agreement. Strategy and strategic position depend on goals, beliefs, information, resources, constraints, dependencies, alternatives and expected reactions. Vulnerability, dependency, leverage, threat, coercion, incentive, pressure, constraint and autonomy are separate; vulnerabilities or dependencies may be actual, potential, perceived, misattributed, conditional, asymmetrical or persistent. The capacity to know, decide, refuse, disagree, act, exit or seek review matters. These are analytical representations, not instructions to exploit people.

### Information flows, investigation integrity and institutional oversight

Information access is not a simple permission bit: formal authorization, technical and practical possibility, indirect or former access and actual access may differ. Disclosure distinguishes intended and actual recipients, content, authorization and outcome. InformationCompromise can concern confidentiality, integrity, authenticity, availability, reliability or provenance; even a true and intact artifact can be compromised in one of those dimensions.

Leak analysis distinguishes original author, earliest known holder, first unauthorized discloser, conscious and unwitting intermediaries, intended and actual recipients, beneficiary, organizer and later redistributors. Information changes through propagation, translation, recombination or summarization and can return to its origin through a different route. Sensitive information may be independently inferable from public fragments. Motives are hypotheses. Distributed fragments across compartments do not prove that an organization or any one actor knew the combined conclusion.

**InvestigationIntegrity** is a first-class, multidimensional and contestable object, not a universal trust score. An inquiry can have excellent chain-of-custody records and nevertheless be designed never to consider a consequential alternative. The model examines question-space bias, selection of evidence and witnesses, omitted hypotheses, misleading summaries, contrary evidence, dissent, consistency, provenance and preservation, discriminatory value, independence, coverage, resource allocation, confidentiality, external interference and reviewability. An investigation may create the apparent evidence used to support itself; self-sealing hypotheses and unequal computation across hypotheses do not confer factual support.

Investigators, analysts, operators, oversight bodies and even Niccolò-assisted processes are themselves actors and investigable objects. Oversight creates informational, disciplinary, hierarchical and reputational power. Formal, operational, financial, informational and decisional independence can diverge; capture can be partial, temporary or issue-specific. Complaint handling, closure under pressure, interference, dissent and investigators' autonomy are within the same model. Counterintelligence is a vertical built from these abstractions, not a separate engine: hidden relationships, suspected infiltration, compromised access, changing affiliations and retaliatory accusations must remain contestable rather than infer guilt from affinity or opportunity.

Compartmentalization applies to existence, content, partial content, identity, origin, rationale, conclusion, relationship, review signal and metadata. Real-world secrecy or modeled authority never grants software access. Epistemic need for review and permission to perform it, know its reason or even learn that review is required are different. Confidentiality must also protect derived outputs, including search, summaries, recommendation hints and model context. Actual access does not imply assimilation.

### Protective measures, recovery and grounded recommendations

Epistemic vulnerabilities can emerge from combinations: apparently harmless fragments reveal something sensitive; incompatible obligations, concentrated knowledge, false source independence or an unquestioned premise create a single point of failure. Success can introduce new fragility. A vulnerability is not proof of an actor's guilt.

Protective measures can be preventive, mitigating, containing, corrective, restorative or adaptive. Their purpose, trigger, conditions, duration, review, expiry, reversibility, expected benefit, residual risk and introduced risk matter. Epistemic containment isolates affected routes rather than discarding an entire investigation; recovery identifies usable and independently corroborated material, revises conclusions, restores appropriate controls and records remaining gaps.

An **ActionRecommendation** is an attributable reasoning object with a recipient, purpose, context, rationale, grounds, conditions, alternative actions, anticipated consequences, uncertainty, risks, reversibility, dependencies, expected reactions and possible effects on the investigation. The strength of a recommendation is not the confidence of a suspicion: a proportionate, reversible protective measure may remain appropriate on structural grounds after a personal suspicion is rejected. Doing nothing, delaying, or obtaining more discriminating information are explicit alternatives.

Interventions feed back into the situation: they may change behavior, incentives, trust, vulnerabilities, autonomy, investigative options or the available evidence. Plans, authorization, execution, outcomes and retrospective evaluation remain distinct. Niccolò may recommend, warn and challenge, but **the human retains authority over consequential decisions and external actions**. Modeling a possible act is not permission to perform or facilitate it.

### Semantic reference: how the abstractions connect

The model organizes these domains into six interacting functional slices: **A** (investigable universe), **B** (directed investigation), **C** (reasoning and review), **D** (human dynamics and strategy), **E** (proactive advice), and **F** (integrity and governance). Information and provenance support investigation and human-context reasoning; these inform arguments and assessments; findings inform recommendations; authorized human decisions and new observations feed back into every slice. Integrity, confidentiality, attribution and pervasive deception constrain all of them.

The following relationship families have intentionally different semantics; connections may themselves be attributed, assessed, challenged and revised, and may involve more than two participants.

| Relationship family | Distinction retained |
| --- | --- |
| Provenance | Acquisition, extraction, derivation, transformation and transmission; origin is not support. |
| Epistemic support | Supports, weakens or challenges an assertion or inference; direction and scope matter. |
| Dependence | Jointly necessary, alternative sufficient, complementary, conditional or aspect-specific grounds. |
| Semantic | Exact or contextual equivalence, specialization, implication, overlap, incompatibility and contradiction. |
| Causal | Causes, contributes, enables, prevents, or requires joint conditions; causation is not responsibility. |
| Contextual | Applicability, relevance, scope, time, purpose, scenario and perspective. |
| Actor-epistemic | Belief, knowledge, suspicion, interest, trust, attention and higher-order states attributed to actors. |
| Institutional | Authority, authorization, delegation, obligation and accountability; not truth or product permission. |
| Genealogical | Refinement, supersession, retraction, consolidation, separation and reinterpretation. |
| Composition | Part-whole and group structure; membership does not establish shared knowledge, intent or truth. |

The model explicitly avoids false precision: a credibility assessment is not a universal score, support cannot be automatically transferred between relationship families, and the failure of one route need not invalidate another. Richer distinctions are formalized progressively when they matter; unknown is preferable to unsupported completion.

### Applications and adversarial validation

The same model supports criminal and corporate investigations, intelligence and counterintelligence, internal affairs and independent oversight, litigation and dispute resolution, fraud and audit, governance, strategic due diligence and negotiation, research, and sensitive or isolated deployments. It can examine an investigation itself with the same discipline used to examine its subject.

The [full epistemological reference](docs/product/EPISTEMOLOGICAL_MODEL_AND_CAPABILITIES.md#32-twenty-six-adversarial-cases-used-to-attack-the-model) includes 26 conceptual adversarial cases covering false independence, partial contamination, hindsight, deceptive truths, mistaken identity, compartmented knowledge, investigation-induced evidence, selection bias, apparent contradiction, authority versus resolution, circular grounding, scenario contamination, nonexclusive hypotheses, nested beliefs, self-sealing hypotheses, self-contamination, robust recommendations, collective knowledge, silence, conflicting obligations and authorizations, confidential revision, resource limits, hidden premises, invalid support propagation, simultaneous compromise and weaponized formalism. These cases define behavioral challenges, not a claim of completed benchmarking.

Version 0.0.1 targets complete semantic capability through an expert's structured authoring and review, including meaningful reasoning over the distinctions above, not eager decomposition of every item. The [investigator-assisted MVP contract](docs/architecture/INVESTIGATOR_ASSISTED_MVP.md) and [external-artifact contract](docs/architecture/NICCOLO_MVP_EXTERNAL_ARTIFACTS_AND_PARALLEL_OBSERVATION_CONTRACT.md) govern the operational boundary; complete epistemology does not mean autonomous artifact parsing, unrestricted actions or a general-purpose truth oracle.

### Explicit authoring and the DSL-first development path

The 0.0.1 investigator directly authors the epistemological structure through graphical or form-based Workbench controls, or a compact, readable domain-specific language (DSL) designed for efficient expert use. Both operate on the same canonical model. Ordinary-language sentences, including apparently simple ones, are retained as reference material; they are not interpreted automatically, nor used to fill fields or create relationships. Text within an explicitly chosen abstraction is still human-authored. The investigator can link relevant text passages to specific objects and relationships.

The DSL will compile deterministically to typed epistemological operations and persistent abstractions, subject to syntax, type, domain, authorization and provenance validation. Authoring and deterministic analysis must be useful with no LLM connected. Grammar and syntax will be designed and tested against the full model, not fixed prematurely. An invalid or incomplete declaration must not invite invented content.

**Only after the DSL and its deterministic compiler are thoroughly tested** will Niccolò experiment with natural-language interpretation: an LLM translates the investigator's original text into candidate DSL; the same compiler validates it, produces an inspectable change set, and after explicit human review/adoption the operations become persistent epistemological abstractions and relations. The LLM does not directly create canonical graph objects or write to the database. Original text, relevant source passages, machine proposal and human revision remain distinct and traceable. Linguistic ambiguities and incomplete formalization remain explicit; formal validity alone does not establish truth or fidelity to the original text.

The [epistemic authoring and DSL-first contract](docs/architecture/EPISTEMIC_AUTHORING_DSL_CONTRACT.md) specifies the sequencing, provenance and validation boundaries.

## A typical Situation

Imagine two people describing the same event differently in private email and a group conversation. In the restricted MVP, the user can reference both external records, explicitly supply the relevant descriptions or transcriptions with attribution and scope, add a personal recollection as a reference, and explicitly author the relevant epistemological structure to explore: *What can I reasonably conclude, what remains ambiguous, and what should I ask next?*

Niccolò should show which statements have documentary support, distinguish a copied report from an independent observation, identify apparent tensions without inventing motives, trace the consequences of hypotheses or what-if assumptions explicitly authored by the investigator, and propose a few targeted ways to clarify the picture. A user can reject an interpretation as wrong, say that the evidence is insufficient, or say they do not know; those responses are not treated as interchangeable.

If new context arrives, the previous analysis remains associated with the evidence and assumptions available at the time. A new analysis can explicitly revisit it rather than rewriting history.

The same pattern applies to research, interpersonal communication, decision preparation, and other evidence-rich human situations. Niccolò is **not** a substitute for professional legal, clinical, or other regulated judgment.

## Illustrative adversarial use case

For a detailed example of Niccolò reasoning about humans under conflicting incentives, uncertain provenance, distrusted operators, politically sensitive context, and a consequential decision, see **[The Aurelius & Finch Bonus Review](docs/product/USE_CASE_LAW_FIRM_BONUS_REVIEW.md)** or the **[PDF edition](docs/product/USE_CASE_LAW_FIRM_BONUS_REVIEW.pdf)**.

The four-round [Alder Bend acceptance replay](docs/product/ALDER_BEND_SITUATION_BIBLE.md#replay-contínuo-da-primeira-parte) follows a disappearance inquiry and a parallel audit through corrections, an explicit handoff, and a human decision review.

## Using the product

The intended experience is organized around a Situation, rather than a single isolated prompt:

1. **Start with an intention.** Describe the situation, a concern, or a decision to explore.
2. **Add explicit material and structure.** Reference artifacts where they already live and supply attributed descriptions, transcriptions or recollections as reference material. Author claims, assumptions, relationships and preferences explicitly through the Workbench or intended DSL. The MVP accepts no file upload, invokes no artifact parser, and does not interpret ordinary-language notes automatically.
3. **Explore.** Review attributed claims, disagreements, human-authored alternative explanations, their structural impacts, open questions, and the system's proposed next investigative steps.
4. **Steer.** Correct, reject, question, prioritize, and add context whenever useful. A human correction creates a traceable revision rather than silently overwriting the record.
5. **Decide what happens next.** Choose whether to pursue a lead, request more information, revisit an answer, or stop. Review and approval are not automatic permission to execute external actions.

The local web interface is intentionally functional and visually restrained. Some product workflows described above require further integration; see **[Product coverage](#product-coverage-implemented-and-planned)**.

## Architecture

```text
                        Human / first-party web UI
                                    |
                      React application (frontend/)
                                    |
                           HTTP BFF / API
                                    |
              Situation, analysis and operation services
                      /             |              \
          artifact and         bounded agentic       model integration
          reasoning models      step controller        (evolving)
                      \             |              /
                         PostgreSQL / SQLx
                                    |
                      immutable revisions, evidence,
                      decisions, provenance and events
```

- **Core:** Rust; explicit domain models for evidence attribution, provenance, Situation revisions, claims, uncertainty, review, and human control.
- **Persistence:** PostgreSQL with SQLx, workspace-scoped relationships, migrations, and row-level security boundaries.
- **Backend:** Axum HTTP API with a durable operation model. Synchronous, asynchronous, and pull-oriented observation are different ways to interact with the same underlying operation.
- **Controller:** A bounded, versioned graph of investigative steps with dependencies, hard budgets, stop conditions, and human pause/resume boundaries.
- **Frontend:** React, React Router, TanStack Query, Zustand, React Hook Form, and Zod.
- **Model layer:** provider/model interaction and evaluation are independent concerns; the core must not assume that a generated answer is evidence or that a model may authorize action.

Technical details and architectural contracts: [Investigator-assisted MVP](docs/architecture/INVESTIGATOR_ASSISTED_MVP.md), [parser-free external artifacts and parallel observation](docs/architecture/NICCOLO_MVP_EXTERNAL_ARTIFACTS_AND_PARALLEL_OBSERVATION_CONTRACT.md), [MVP composite evidence and human-guided circumstances](docs/architecture/MVP_COMPOSITE_EVIDENCE_AND_HUMAN_GUIDED_CONTEXT.md) (historical context where it conflicts), [MVP_ARCHITECTURE_V250.md](dev-flow/checkpoints/MVP_ARCHITECTURE_V250.md), [COMPETITIVE_EVALUATION.md](docs/product/COMPETITIVE_EVALUATION.md), and the focused engineering documents in the repository.

## First-time setup on one PC

If you want only the shortest user path, follow the **[First-user MVP walkthrough](docs/product/FIRST_USER_MVP_WALKTHROUGH.md)**.

For a **new, dedicated PostgreSQL 17 database**, the MVP provides a first-run
bootstrap that builds the React UI and Rust server, applies SQL migrations,
creates a restricted API login, and issues a 30-day private bearer token.

Prerequisites: Node.js/npm, Rust 1.99.1, PostgreSQL 17 client tools (`psql`),
and a running PostgreSQL server/database that the provided admin account owns.
On Windows, use Git Bash.

Set `NICCOLO_PG_ADMIN_URL` and `NICCOLO_PG_SECURE_PASSWORD` in your shell's
environment (do not include them in git commits or shared logs), then run:

```bash
bash scripts/bootstrap-local-mvp.sh
```

The script refuses to overwrite a previously initialized database or local
credentials. It also refuses to change the password of an existing
`niccolo_secure` PostgreSQL role: **roles belong to the whole PostgreSQL
cluster**, not just a database. Use a dedicated cluster for an independent
installation rather than letting bootstrap silently modify another
installation's service credentials.

The local API listens on loopback port `38080` by default. Set `NICCOLO_API_PORT`
before bootstrap to select a different port. Bootstrap records it in the local
configuration and uses it in the prepared browser URL.

It writes private files under the ignored `.niccolo-local/` folder:
`local.env` (restricted service DB URL), `identifiers.txt` (workspace and
Situation identifiers), and `token.txt` (bearer token). Treat the folder
as sensitive even on Windows filesystems where `chmod` may not enforce ACLs.

For earlier optional model experiments (not required or part of the 0.0.1 reference-to-structure authoring path), one may configure a local OpenAI-compatible model runtime. Configure
`NICCOLO_LLM_BASE_URL` (for example `http://127.0.0.1:11434/v1`) and
`NICCOLO_LLM_MODEL` before starting the API. Keyless HTTP is permitted only
on loopback; remote HTTPS providers require `NICCOLO_LLM_API_KEY`. For slower models,
set `NICCOLO_LLM_MAX_TIME_SECS` before starting. Its default is 25 seconds, with a
configurable range of 1 to 120 seconds. Explicit analysis operation budgets still apply.
Use the provider base URL through its version path, for example `/v1`.
Supply credentials through `NICCOLO_LLM_API_KEY` and keep query parameters
and fragments out of the base URL. Some local models require
`NICCOLO_LLM_JSON_MODE=false`.

For repeated local use, those exports may be kept in the ignored private file
`.niccolo-local/model.env`; `scripts/start-local-mvp.sh` sources it
automatically when present. Keep any API key in that private file, never in the
prepared browser URL or repository.

Start the already-bootstrapped local MVP with one command:

```bash
bash scripts/start-local-mvp.sh
```

The helper prints a prepared loopback URL containing only the non-secret
workspace and Situation identifiers. Open that URL, paste the bearer token from
`.niccolo-local/token.txt`, and choose **Connect**. The token is deliberately
never placed in the URL or printed by the start helper.

The prepared URL is also stored in `.niccolo-local/prepared-url.txt`. The
first Situation is then created from the web interface by entering its focus.
This is a local single-PC workflow, **not** an Internet-facing or
production-hardening guide. The setup currently assumes the user has installed
PostgreSQL already.

## Run locally

For an MVP binary containing the **current** React interface, use `bash scripts/build-mvp.sh` after installing the prerequisites below. This command builds `frontend/dist` before compiling `niccolo-api`, whose embedded HTML/JavaScript/CSS are captured at Rust compile time. Running Cargo alone after changing React sources can serve stale UI assets.


### Prerequisites

- Linux environment with Rust/Cargo compatible with this repository (the offline toolchain bundle targets Rust 1.99.1).
- PostgreSQL 17 and its client tools.
- Node.js and npm for the React frontend.
- A database used **only for development/testing**, plus restricted application credentials for API operations.
- Dependencies from the configured Cargo vendor/cache and npm lockfile, or a permitted online installation source.

The backend can be exercised independently of the frontend. Do not use live personal records for initial setup or tests.

### 1. Verify the Rust core

From the repository root:

```bash
cargo test --offline
cargo run --offline --bin niccolo-demo
```

If you have not installed the offline Cargo cache, run the equivalent commands without `--offline` after configuring access to dependencies. The exact test selection requiring PostgreSQL is controlled by the `pg-integration` feature.

### 2. Prepare PostgreSQL

Create a **disposable database** and separate database accounts for migration/administration and restricted runtime access. Apply SQL files from `sql/` **in ascending filename order**, including migrations added after earlier architecture checkpoints.

The API needs a dedicated non-superuser connection that passes its role and authorization checks. The database owner URL must not be supplied to the HTTP process.

Environment variables used by the repository's validation and service tooling:

| Variable | Purpose |
| --- | --- |
| `NICCOLO_PG_ADMIN_URL` | Owner/admin connection for controlled migrations and test fixtures. |
| `NICCOLO_PG_SERVICE_URL` | Restricted legacy service connection used by applicable integration tests. |
| `NICCOLO_PG_SECURE_URL` | Dedicated restricted API connection used by the HTTP service and current validation suites. |
| `NICCOLO_API_PORT` | Optional loopback API port; default `38080`. |

Provisioning roles, schema migrations, and token issuance are security-sensitive setup tasks. Follow the database and API instructions in [HTTP_AUTH_V007.md](docs/reference/HTTP_AUTH_V007.md) and the corresponding newer migration scripts; do not use an administrator URL as the runtime credential.

### 3. Run the API

With the secure runtime database URL configured:

```bash
cargo run --offline --bin niccolo-api
```

The service binds to `127.0.0.1` and defaults to port `38080`.

```bash
curl -i http://127.0.0.1:38080/healthz
curl -i http://127.0.0.1:38080/readyz
```

`/healthz` checks liveness; `/readyz` also evaluates selected database/runtime prerequisites. An HTTP 200 from either endpoint is not a certification of production security.

Workspace operations require a token and workspace-specific authorization. The operator CLI `niccolo-provision` is intended for trusted local provisioning, not public user registration. See [HTTP_AUTH_V007.md](docs/reference/HTTP_AUTH_V007.md) for its command syntax and the documented API authorization boundary.

The [artifact relationship API reference](docs/reference/ARTIFACT_RELATIONSHIPS.md) covers discovery, dated assertions, corrections, and withdrawals. The [Workbench analysis history reference](docs/reference/WORKBENCH_ANALYSIS_HISTORY.md) covers frozen route decisions, attributed passages, and published citations.

### 4. Run the React frontend

```bash
cd frontend
npm ci
npm run dev
```

To build and test it:

```bash
npm test
npm run build
```

The development UI and the loopback API are distinct processes. Configure their local connectivity according to your development environment; the React development server alone does not provision a PostgreSQL database or bypass API authentication.

### 5. Validate changes

For Rust formatting, linting, and tests:

```bash
cargo fmt --all -- --check
cargo clippy --offline --all-targets --features pg-integration -- -D warnings
cargo test --offline --all-targets --features pg-integration
```

Integration suites require the configured disposable PostgreSQL database, schema, and appropriate roles. The repository's `scripts/run-v*-validation.sh` scripts reproduce focused historical checkpoints. `scripts/run-v030-validation.sh`, for example, requires the three PostgreSQL URLs listed above. A successful older checkpoint is **not** a substitute for testing all subsequently changed modules and migrations.

The normal `niccolo-api` build and the current `pg-integration` acceptance tests are parser-free. Historical import code requires the independent `legacy-source-import` feature; `legacy-pg-integration` combines it with PostgreSQL fixtures only for deliberately selected compatibility tests while those paths are retired. None of these test features is part of the restricted MVP runtime. The historical `niccolo-source-demo` binary cannot be built without explicit compatibility activation.

For the current restricted-MVP acceptance boundary, run `bash scripts/run-parser-free-mvp-validation.sh`. It checks the default API build, unit tests, PostgreSQL artifact contracts, retired byte routes, browser regressions, and the production bundle as one explicit gate.

## Building on Niccolò

The backend is organized by responsibility rather than by one undifferentiated reasoning prompt:

| Area | Starting points |
| --- | --- |
| HTTP endpoints and entrypoint | `src/api.rs`, `src/api_main.rs` |
| Situation revisions and storage | `src/situation.rs`, `src/situation_store.rs` |
| Parser-free artifact references and representations | `src/artifacts.rs`, `src/reasoning_packet.rs` |
| Historical import compatibility (not MVP runtime) | `src/source_import.rs`, `src/postgres_ingest.rs` |
| Analysis, claims, and review | `src/analysis_*.rs`, `src/review_*.rs` |
| Human feedback, decisions, and authorization | `src/human_*.rs`, `src/action_authorization.rs` |
| Durable operations and agentic orchestration | `src/bff_*.rs`, `src/agentic_*.rs` |
| Database schema | `sql/` sequential migrations |
| First-party web application | `frontend/src/` |
| Behavioral and integration tests | `tests/`, `frontend/src/**/*.test.js`, validation scripts |

When extending the system, preserve the distinctions between *source*, *attributed statement*, *human contribution*, *human-authored hypothesis or assumption*, *system analysis*, and *verified observation*. Preserve historical analysis snapshots, human-originated decisions and workspace boundaries. Tests should assert these invariants, not only happy-path HTTP results.

A useful development sequence is: identify the domain invariant; add a migration/domain contract if required; implement the service/API boundary; add adversarial and authorization tests; exercise the relevant human interaction; update documentation of the public interface.

## Product coverage: implemented and planned

The two categories below are intentionally explicit. **A planned capability belongs in a product README when it explains what Niccolò is meant to become; it must not be mistaken for a working feature.**

### Established engineering foundations in this repository

- Provenance-aware artifact, representation, source, and evidence models, including multi-parent derivations and withdrawal-sensitive traversal.
- Parser-free external-artifact identities, declared storage references, attributed human representations, qualified relationships, immutable Situation revisions, and frozen reasoning packets.
- Runtime and browser boundaries that accept no file upload, expose no PDF preview, retain no new artifact bytes, dereference no locator, and invoke no parser in the restricted MVP.
- Persistent Situations, human contributions, corrections, retractions, and immutable analysis-input snapshots.
- Claims, support relationships, alternative interpretations, uncertainties, review/feedback records, and reanalysis lineage.
- Deterministic Workbench impact analysis for explicitly human-authored hypotheses and what-if assumptions: explicit grounding routes, downstream conclusions, contradictions, and testing questions remain inspectable without becoming truth claims or aggregate scores.
- Experimental model-assisted drafting, prose description, and question/what-if suggestion paths exist in the repository. These are earlier implementation experiments, not the current 0.0.1 authoring contract. Natural-language input must not populate the canonical model through direct machine drafts in the new authoring path; the future translator is gated on the tested DSL compiler.
- Workspace-scoped PostgreSQL persistence, documented bearer authorization boundaries, local HTTP endpoints, and integration tests.
- Durable BFF operations with multiple observation styles; structured, budgeted agentic-controller primitives.
- A first-party React interface and associated client-state/test infrastructure.

These foundations are not equivalent to a complete consumer onboarding, production-ready data security, or end-to-end autonomous analysis service.

### Product direction and planned capabilities

The complete epistemological model described above is the version 0.0.1 pre-MVP target. This subsection describes product workflow and operational direction; it does not defer any of the model's semantic domains to a later release.

- **Human-centered discovery:** proactive but bounded exploration of a Situation, including two or three promising investigative leads with reasons and evidence gaps.
- **DSL-first authoring:** design a practical expert DSL, compile it deterministically to the same typed operations used by graphical authoring, and validate it against the complete model. Only after the compiler is well tested, evaluate LLM translation of ordinary-language input into reviewable candidate DSL, not directly into persistent abstractions.
- **Post-MVP artifact interpretation:** evaluate text files, email, messaging, PDFs, images, audio, and video as external artifact observation layers after the MVP. Investigator free-text interpretation is also deferred until the well-tested DSL/compiler boundary is established.
- **Contextual interpretation:** let investigators represent possible motivations, perceptions, misunderstandings, and social dynamics as explicitly human-authored competing hypotheses, never asserted diagnoses or facts about people.
- **Goal-directed reasoning:** select what to investigate next according to the person's purpose, budget, stop conditions, missing evidence, and available tools.
- **Human-guided iteration:** learn from distinct kinds of feedback, preserve provenance and disagreement, and perform selective reanalysis when new information actually changes the question.
- **Model integration and empirical evolution:** evaluate candidate reasoning strategies against reproducible tests, compare model costs and quality, and improve the product without quietly delegating essential authority to a third party.
- **Usable end-to-end experience:** explicit artifact references, attributed representations, inspectable reasoning, informed decisions, and controlled next actions through the product interface.
- **Cohort and operational readiness:** robust authorization, privacy, retention/deletion, observability, deployment, and adversarial validation appropriate to real-world use.

The direction is not a roadmap guarantee or a claim that all these integrations are already active. Engineering checkpoint records and detailed test limitations belong in their respective technical documents, not interleaved with the product introduction.

## Safety and reasoning principles

- **The human owns the decision.** Suggestions, reviews, and approvals are distinct from permission to perform an external action.
- **Attribution before assertion.** A statement about someone's beliefs remains attributed; repeated copies are not independent witnesses.
- **Uncertainty must survive.** The system should say what it does not know, present plausible alternatives, and ask questions when evidence matters.
- **History is not rewritten.** New context can justify reanalysis without retroactively changing what an earlier answer saw.
- **Security must be demonstrated.** Workspace scoping and RLS are components of a security architecture, not a substitute for a reviewed deployment boundary.

## Further reading

- [Epistemic authoring and DSL-first contract](docs/architecture/EPISTEMIC_AUTHORING_DSL_CONTRACT.md) — graphical and textual expert authoring, deterministic compilation, source attribution, and the later natural-language-to-DSL interface.
- [Epistemological model and capabilities](docs/product/EPISTEMOLOGICAL_MODEL_AND_CAPABILITIES.md) — complete conceptual design, semantic reference, six functional slices, adversarial cases and research foundations; [PDF edition](docs/product/EPISTEMOLOGICAL_MODEL_AND_CAPABILITIES.pdf).
- [MVP_ARCHITECTURE_V250.md](dev-flow/checkpoints/MVP_ARCHITECTURE_V250.md) — domain, BFF, controller and frontend architecture.
- [HTTP_AUTH_V007.md](docs/reference/HTTP_AUTH_V007.md) — local API authorization model and development provisioning.
- [SITUATIONS_V016.md](docs/reference/SITUATIONS_V016.md) — Situation state and immutable revisions.
- [COMPETITIVE_EVALUATION.md](docs/product/COMPETITIVE_EVALUATION.md) — benchmarking and candidate algorithm evolution.
- `sql/` and `scripts/` — executable schema and validation assets.
- [Documentation guide](docs/README.md) — current product orientation and technical references.
- [Engineering history](dev-flow/README.md) — historical checkpoints, validation records, and decisions (not current product claims).
