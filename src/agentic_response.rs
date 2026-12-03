//! The model-facing response contract and its invocation-scoped identifiers.

use crate::reasoning_packet::FrozenInputPacket;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use uuid::Uuid;

const UPDATE_STEPS: &[&str] = &[
    "ASSESS_CONTEXT",
    "CHECK_ASSUMPTIONS",
    "CHECK_ALTERNATIVES",
    "PROPOSE_CLARIFICATION",
];

pub(crate) fn is_update(step: &str) -> bool {
    UPDATE_STEPS.contains(&step)
}

const GAP_SOURCE_RULE: &str = "When proposing a gap to obtain a known document itself, set source_target. For a cited original use the citing representation_id and the integer citation_index from its citation_context. For the complete version of a supplied excerpt use that representation_id and null citation_index. Copy the ID exactly. Ask for the original itself; a different summary cannot establish what the original says. Check for an existing gap with the same target. Omit source_target for gaps about material whose document is unidentified.";

fn gap_source_example() -> Value {
    json!({"representation_id":"supplied artifact representation UUID","citation_index":null})
}

pub(crate) fn requires_representation_passages(input: &FrozenInputPacket) -> bool {
    !input.artifact_representations.is_empty()
        && input.source_fragments.is_empty()
        && input.contributions.is_empty()
        && input.workbench_support.as_ref().is_none_or(|basis| {
            !basis
                .routes
                .iter()
                .any(|route| route.suspended_by_decision_id.is_none() && !route.grounds_truncated)
        })
}

pub(crate) fn contract(step: &str, input: &FrozenInputPacket) -> Value {
    if step == "SYNTHESIZE" {
        let mut links = json!({});
        if !input.source_fragments.is_empty() {
            links["source_links"] = json!([{
                "claim_id":"claim_1","evidence_id":"existing source fragment UUID",
                "relation":"SUPPORTS_AS_USED | CONTRADICTS_AS_USED | CONTEXT_ONLY"
            }]);
        }
        if !input.contributions.is_empty() {
            links["context_links"] = json!([{
                "claim_id":"claim_1","contribution_id":"existing contribution UUID",
                "relation":"INFORMS | QUALIFIES | CONFLICTS_WITH_REPORTED_CONTEXT"
            }]);
        }
        if !input.artifact_representations.is_empty() {
            links["representation_links"] = json!([{
                "claim_id":"claim_1","representation_id":"source_1",
                "excerpt":"exact contiguous quotation from that representation",
                "relation":"SUPPORTS_AS_USED | CONTRADICTS_AS_USED | CONTEXT_ONLY"
            }]);
        }
        if input.workbench_support.as_ref().is_some_and(|basis| {
            basis
                .routes
                .iter()
                .any(|route| route.suspended_by_decision_id.is_none() && !route.grounds_truncated)
        }) {
            links["workbench_support_links"] = json!([{
                "claim_id":"claim_1","argument_id":"frozen Workbench argument UUID",
                "grounding_set_id":"frozen Workbench route UUID"
            }]);
        }
        let citation_rule = if input.artifact_representations.iter().any(|piece| {
            piece
                .source_attribution
                .as_ref()
                .is_some_and(|source| !source.citation_context.is_empty())
        }) {
            "Apply each citation_context.scope_note to its cited_sources[citation_index]. Attribute reported statements and quotes to the piece containing them. A true cited_label_in_excerpt records the label in both the excerpt and the metadata. False means no verbatim match. A citation alone does not identify a speaker, an affiliation, or a direct endorsement. If a citation lacks a context entry, leave availability unresolved."
        } else {
            "If source_attribution.cited_sources is nonempty, use this distinction in the answer and claims: the supplied piece reports the statement and cites another source. Keep the quoted words attached to the supplied piece. A citation does not establish that its target contains those words. For example, if a report says that a bridge passed inspection and lists an engineer's email as its source, write that the report says the bridge passed and cites the email. Do not write that the email says the bridge passed. If an excerpt from the email is separately supplied, attribute only that excerpt's own words to the email."
        };
        let mut contract = json!({
            "response_example":{
                "niccolo_artifact":{
                    "answer_text":"Answer the inquiry goal with named sources and qualifications.",
                    "coverage_note":"State what the available sources cover and the material gaps.",
                    "claims":[{"claim_id":"claim_1","ordinal":1,"kind":"OBSERVATION","text":"An attributed finding."}],
                    "evidence_gaps":[{"gap_id":"gap_1","claim_id":"claim_1","description":"Information still needed","requested_source_kind":null}],
                    "clarifications":[{"question_id":"question_1","text":"What evidence could answer the gap?","reason":"Why it would matter"}]
                }
            },
            "required_artifact_fields":["answer_text","coverage_note","claims"],
            "claim_kinds":["OBSERVATION","INFERENCE","RECOMMENDATION","UNCERTAINTY"],
            "optional_link_fields":links,
            "instructions":[
                "Return an object with niccolo_artifact at the top level, using only the shown artifact fields. Use a few material claims with consecutive ordinals and distinct local IDs like claim_1 and claim_2.",
                "Always include answer_text, coverage_note and claims inside niccolo_artifact. Write coverage_note as a separate string describing the available material and what it leaves unknown.",
                "Each claim contains exactly claim_id, ordinal, kind and text. Put attribution, qualifications and source names in text. Never add fields such as links, sources, attribution, or certainty to a claim.",
                "Put any links and gaps beside claims inside niccolo_artifact, using claim_id to refer to a claim. Omit unused optional fields. For new entries use the shown local labels, never copy existing IDs into them.",
                "When a summary or transcript cites an unavailable original, attribute the reported statement to the available piece in every claim and in the answer. Mark the original position unverified and name the original as the next source to obtain. Do not promote the reported statement to an inference about what the original actually says.",
                "For example, if a briefing reports that an inspection passed and cites a missing inspection report, write that the briefing reports a pass and cites the report. Leave the inspection result open and request the original report.",
                "Identify each piece by its own label and issuer or author where supplied. A cited author does not become the author of the summary. Keep those roles distinct in answer_text, coverage_note and the claims.",
                "Use source_attribution.source_label to name the piece represented by content. written_by and spoken_by describe that piece. transcribed_by and producer_label describe the preparation of the supplied representation. Treat unset roles as unknown. A citation, issuer or transcriber does not identify an email's recipient.",
                citation_rule,
                "Request the cited document itself to check an attribution. Another copy of a summary cannot verify what the cited document says. If a direct account is already supplied, seek independent evidence of the narrated event when the goal asks whether it occurred.",
                "When an excerpt from the cited source is supplied, compare it with the derived material. If the derived excerpt leaves out a condition, explicitly name the omitted condition in both the answer and the comparison claim. Leave wider context and unsupported outcomes open.",
                "For each status, explicitly name the activity, item or document the source gives that status. A completed review or visit establishes only the reported status of that activity. A document sent for signature does not establish signature or the completion or progress of the underlying work. Leave that work unresolved unless a supplied passage establishes its status. For an unresolved outcome, prioritize a source that directly establishes that outcome.",
                "Name and quote the supplied external passage briefly when using it. Keep the answer and structured claims consistent. Identify the most useful next source if needed.",
                "Do not repeat existing evidence gaps from the reasoning packet. A gap describes missing material, not a copy of a claim or recommendation.",
                "Use only link types listed in optional_link_fields. Copy source keys from representation_refs for representation links and external UUIDs exactly for other references. Omit unused optional fields.",
                "Keep observations, source statements and inferences distinct. Hypotheses and what-if assumptions require human authorship. Do not execute actions."
            ],
            "niccolo_rules":{
                "workbench_shared_origin_guidance":"Use workbench_support.shared_artifact_origins to identify support routes with a recorded common origin. When citing those routes for the same claim, describe the shared origin and count it once for corroboration. Treat the recorded derivation as attributed. Missing or truncated provenance leaves independence unresolved.",
                "suspended_or_truncated_workbench_routes_cannot_be_used_as_support":true,
                "suspended_workbench_routes_may_be_explained_as_history":true
            }
        });
        let instructions = contract["instructions"].as_array_mut().unwrap();
        if !input.artifact_representations.is_empty() {
            instructions.push(json!("For every claim that uses supplied artifact text, add representation_links beside claims. Put the short key from input.representation_refs (such as source_1) in representation_id. Each key maps to the exact UUID shown with the source text. Copy a unique exact substring from that source's content, without ellipses or paraphrase. A comparison uses a passage from each piece it compares. A recommendation or uncertainty can cite the passage that supplies its context."));
            instructions.push(json!(GAP_SOURCE_RULE));
        }
        if requires_representation_passages(input) {
            instructions.push(json!("Every claim must have at least one representation link. Omit a claim for which you cannot select a passage."));
        }
        if !input.artifact_representations.is_empty() {
            contract["response_example"]["niccolo_artifact"]["evidence_gaps"][0]["source_target"] =
                gap_source_example();
        }
        contract
    } else if is_update(step) {
        update_contract(step, input)
    } else if step == "CHALLENGE_SYNTHESIS" {
        json!({
            "response_example":{"niccolo_challenge":{
                "challenges":[{"challenge_id":"challenge_1","kind":"COVERAGE_GAP","text":"A material limitation grounded in the supplied material.","materiality":60}]
            }},
            "challenge_kinds":["COUNTEREVIDENCE","ALTERNATIVE","ASSUMPTION_RISK","COVERAGE_GAP","OTHER"],
            "instructions":[
                "Return an object with niccolo_challenge at the top level. Inside niccolo_challenge, use only the challenges field. Use distinct local IDs like challenge_1 and integer materiality from 0 to 100.",
                "Choose kind exactly from challenge_kinds. Use COVERAGE_GAP for a missing original or incomplete attribution, and OTHER for an issue outside the other kinds. Describe the specific limitation in text.",
                "Challenge unsupported attribution, counterevidence and coverage. Keep human-authored hypotheses as the only interpretations in scope.",
                "Return challenges: [] when no material challenge is warranted. Do not execute actions."
            ]
        })
    } else {
        json!({"response_example":{"purpose":step,"status":"ok"}})
    }
}

fn update_contract(step: &str, input: &FrozenInputPacket) -> Value {
    let mut fields = json!({
        "used_contribution_ids":["existing human contribution UUID"],
        "evidence_gaps":[{"gap_id":"gap_1","description":"Material information that remains missing","requested_source_kind":null}],
        "clarifications":[{
            "question_id":"question_1","text":"A discriminating question","reason":"Why the answer bears on the goal",
            "possible_outcomes":[{"outcome_id":"outcome_1","label":"One bounded answer","effect_note":"How it would change the inquiry"}],
            "decision_relevance":70,"acquisition_cost":20,"cheaper_alternative":null
        }]
    });
    if step == "CHECK_ALTERNATIVES" {
        fields["source_queries"] = json!([{
            "query_id":"query_1","query":"Search text for material already in the Situation",
            "rationale":"Why to look","expected_observation":"What would be informative",
            "direction":"DISCRIMINATE","interpretation_id":null
        }]);
    }
    let mut instructions = vec![
        "Return an object with niccolo_update at the top level, containing actual case data. Return an empty niccolo_update if this step has no applicable update.",
        "Use only the listed optional fields with their exact item keys. Compare against reasoning_packet.evidence_gaps and reasoning_packet.clarifications, and do not reissue entries already there. For a new entry, always use a local label with the shown prefix. Never copy a UUID into a new entry's ID.",
        "One material gap or discriminating question is usually sufficient. Seek any missing original when a summary alone attributes a statement to it.",
        "Human context is not evidence. Do not create hypotheses or assumptions. Preserve attribution, temporality, source scope and human authority.",
        "Source queries are allowed only in CHECK_ALTERNATIVES. They search frozen material and do not establish facts. Scores are scheduling heuristics, not truth probabilities.",
        "Actor labels, affiliations, authorization, source scope and hash continuity do not establish awareness, influence, misconduct, neutrality or credibility. Ground those distinctions in case-specific observations.",
        "Distinguish what is unavailable from evidence of absence. State material conditions that would reverse a conclusion where relevant.",
    ];
    if step == "CHECK_ASSUMPTIONS" {
        instructions.push("Only assess human-authored what-if assumptions in this step. If none are present, return an empty niccolo_update.");
    }
    if !input.artifact_representations.is_empty() {
        fields["evidence_gaps"][0]["source_target"] = gap_source_example();
        instructions.push(GAP_SOURCE_RULE);
    }
    json!({
        "response_example":{"niccolo_update":{}},
        "optional_update_fields":fields,
        "instructions":instructions
    })
}

fn local_id(label: &str, prefix: &str, scope: Uuid) -> Option<Uuid> {
    let suffix = label.strip_prefix(prefix)?;
    if suffix.is_empty()
        || suffix.len() > 64
        || !suffix
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
    {
        return None;
    }
    Some(scoped_id(scope, label))
}

fn scoped_id(scope: Uuid, key: &str) -> Uuid {
    // Retries of the same recorded response resolve to the same backend IDs.
    let mut digest = Sha256::new();
    digest.update(b"niccolo-model-local-id");
    digest.update(scope.as_bytes());
    digest.update(key.as_bytes());
    let bytes = digest.finalize();
    uuid::Builder::from_custom_bytes(bytes[..16].try_into().unwrap()).into_uuid()
}

fn resolve_claim_id(row: &mut Value, scope: Uuid) {
    if let Some(id) = row["claim_id"]
        .as_str()
        .and_then(|label| local_id(label, "claim_", scope))
    {
        row["claim_id"] = json!(id);
    }
}

fn assign_proposal_id(row: &mut Value, field: &str, scope: Uuid, index: usize) -> Option<Uuid> {
    let object = row.as_object_mut()?;
    // No other field in this response points to these new proposals. The
    // position identifies the entry without trusting an ID from the model.
    let id = scoped_id(scope, &format!("{field}:position:{index}"));
    object.insert(field.into(), json!(id));
    Some(id)
}

fn rows<'a>(value: &'a mut Value, field: &str) -> impl Iterator<Item = &'a mut Value> {
    value
        .get_mut(field)
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
}

fn assign_row_ids(document: &mut Value, collection: &str, field: &str, scope: Uuid) {
    for (index, row) in rows(document, collection).enumerate() {
        assign_proposal_id(row, field, scope, index);
    }
}

fn assign_proposal_ids(document: &mut Value, invocation: Uuid) {
    assign_row_ids(document, "evidence_gaps", "gap_id", invocation);
    for (index, question) in rows(document, "clarifications").enumerate() {
        if let Some(scope) = assign_proposal_id(question, "question_id", invocation, index) {
            assign_row_ids(question, "possible_outcomes", "outcome_id", scope);
        }
    }
}

pub(crate) fn representation_refs(input: &FrozenInputPacket) -> BTreeMap<String, Uuid> {
    input
        .artifact_representations
        .iter()
        .enumerate()
        .map(|(index, source)| (format!("source_{}", index + 1), source.representation_id))
        .collect()
}

pub(crate) fn resolve_representation_refs(response: &mut Value, refs: &BTreeMap<String, Uuid>) {
    let resolve = |value: &mut Value| {
        if let Some(reference) = value.get_mut("representation_id")
            && let Some(id) = reference.as_str().and_then(|label| refs.get(label))
        {
            *reference = json!(id);
        }
    };
    if let Some(artifact) = response.get_mut("niccolo_artifact") {
        for link in rows(artifact, "representation_links") {
            resolve(link);
        }
        for gap in rows(artifact, "evidence_gaps") {
            if let Some(target) = gap.get_mut("source_target") {
                resolve(target);
            }
        }
    }
}

pub(crate) fn resolve_local_ids(step: &str, response: &Value, invocation: Uuid) -> Value {
    let mut resolved = response.clone();
    if step == "SYNTHESIZE" {
        let Some(artifact) = resolved.get_mut("niccolo_artifact") else {
            return resolved;
        };
        for collection in [
            "claims",
            "workbench_support_links",
            "source_links",
            "representation_links",
            "context_links",
            "evidence_gaps",
        ] {
            for row in rows(artifact, collection) {
                resolve_claim_id(row, invocation);
            }
        }
        assign_proposal_ids(artifact, invocation);
    } else if is_update(step) {
        let Some(update) = resolved.get_mut("niccolo_update") else {
            return resolved;
        };
        assign_proposal_ids(update, invocation);
        assign_row_ids(update, "source_queries", "query_id", invocation);
    } else if step == "CHALLENGE_SYNTHESIS"
        && let Some(challenge) = resolved.get_mut("niccolo_challenge")
    {
        assign_row_ids(challenge, "challenges", "challenge_id", invocation);
    }
    resolved
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{adversarial_challenge, model_artifacts, reasoning_updates};

    #[test]
    fn synthesis_resolves_claim_links_without_rewriting_external_ids() {
        let evidence = Uuid::new_v4();
        let invocation = Uuid::new_v4();
        let response = json!({"niccolo_artifact":{
            "answer_text":"A source reports an arrival.","coverage_note":"One excerpt.",
            "claims":[{"claim_id":"claim_1","ordinal":1,"kind":"OBSERVATION","text":"A source reports an arrival."}],
            "source_links":[{"claim_id":"claim_1","evidence_id":evidence,"relation":"SUPPORTS_AS_USED"}],
            "evidence_gaps":[{"gap_id":"gap_1","claim_id":"claim_1","description":"The departure time is unknown."}]
        }});
        let first = resolve_local_ids("SYNTHESIZE", &response, invocation);
        let parsed = model_artifacts::parse(&first).unwrap().unwrap();
        let claim = parsed.claims[0].claim_id;
        assert_eq!(parsed.source_links[0].claim_id, claim);
        assert_eq!(parsed.source_links[0].evidence_id, evidence);
        assert_eq!(parsed.evidence_gaps[0].claim_id, Some(claim));
        assert_eq!(
            first,
            resolve_local_ids("SYNTHESIZE", &response, invocation)
        );
        assert_ne!(
            first,
            resolve_local_ids("SYNTHESIZE", &response, Uuid::new_v4())
        );
        assert_eq!(
            response["niccolo_artifact"]["claims"][0]["claim_id"],
            "claim_1"
        );

        let mut dangling = response;
        dangling["niccolo_artifact"]["source_links"][0]["claim_id"] = json!("claim_2");
        assert!(
            model_artifacts::parse(&resolve_local_ids("SYNTHESIZE", &dangling, invocation))
                .is_err()
        );
        dangling["niccolo_artifact"]["source_links"][0]["claim_id"] = json!("claim_1");
        dangling["niccolo_artifact"]["source_links"][0]["evidence_id"] = json!("claim_1");
        assert!(
            model_artifacts::parse(&resolve_local_ids("SYNTHESIZE", &dangling, invocation))
                .is_err()
        );
    }

    #[test]
    fn updates_rekey_copied_uuids_and_assign_missing_proposal_ids() {
        let prior_id = Uuid::new_v4();
        let invocation = Uuid::new_v4();
        let response = json!({"niccolo_update":{
            "evidence_gaps":[{"gap_id":prior_id,"description":"Missing source."},
                {"description":"Missing date."},{"gap_id":"assumption_gap_1","description":"Missing record."},
                {"gap_id":"assumption_gap_1","description":"Missing independent observation."}],
            "clarifications":[
                {"question_id":prior_id,"text":"First question?","reason":"First reason.",
                    "possible_outcomes":[{"label":"Yes","effect_note":"Supports the account."},
                        {"outcome_id":null,"label":"No","effect_note":"Weakens the account."}]},
                {"question_id":"question_departure","text":"Second question?","reason":"Second reason.",
                    "possible_outcomes":[{"outcome_id":prior_id,"label":"No","effect_note":"Weakens the account."}]},
                {"text":"Third question?","reason":"Third reason."},
                {"question_id":"assumption_q_1","text":"Fourth question?","reason":"Fourth reason."}
            ]
        }});
        let resolved = resolve_local_ids("ASSESS_CONTEXT", &response, invocation);
        let update = reasoning_updates::parse(&resolved).unwrap().unwrap();
        assert_eq!(
            resolved,
            resolve_local_ids("ASSESS_CONTEXT", &response, invocation)
        );
        assert_ne!(
            resolved,
            resolve_local_ids("ASSESS_CONTEXT", &response, Uuid::new_v4())
        );
        assert_ne!(update.evidence_gaps[0].gap_id, prior_id);
        assert_ne!(
            update.evidence_gaps[0].gap_id,
            update.evidence_gaps[1].gap_id
        );
        assert_ne!(
            update.evidence_gaps[1].gap_id,
            update.evidence_gaps[2].gap_id
        );
        assert_ne!(
            update.evidence_gaps[2].gap_id,
            update.evidence_gaps[3].gap_id
        );
        assert_ne!(
            update.evidence_gaps[0].gap_id,
            update.clarifications[0].question_id
        );
        assert_ne!(update.clarifications[0].question_id, prior_id);
        assert_ne!(
            update.clarifications[1].question_id,
            update.clarifications[2].question_id
        );
        assert_ne!(
            update.clarifications[0].possible_outcomes[0].outcome_id,
            update.clarifications[0].possible_outcomes[1].outcome_id
        );
        assert_ne!(
            update.clarifications[1].possible_outcomes[0].outcome_id,
            prior_id
        );
        assert_eq!(
            response["niccolo_update"]["evidence_gaps"][0]["gap_id"],
            json!(prior_id)
        );

        let mut invalid = response;
        invalid["niccolo_update"]["evidence_gaps"][1] = json!({"gap_id":"gap_1"});
        let invalid = resolve_local_ids("ASSESS_CONTEXT", &invalid, invocation);
        assert!(reasoning_updates::parse(&invalid).is_err());
    }

    #[test]
    fn challenge_id_is_assigned_without_relaxing_the_challenge_schema() {
        let invocation = Uuid::new_v4();
        let mut response = json!({"niccolo_challenge":{"challenges":[{
            "kind":"COVERAGE_GAP","text":"Only one source is available.","materiality":60
        }]}});
        let parse = |response: &Value| {
            adversarial_challenge::parse(&resolve_local_ids(
                "CHALLENGE_SYNTHESIS",
                response,
                invocation,
            ))
        };
        let assigned = parse(&response).unwrap().unwrap().challenges[0].challenge_id;
        response["niccolo_challenge"]["challenges"][0]["challenge_id"] = json!(Uuid::new_v4());
        assert_eq!(
            parse(&response).unwrap().unwrap().challenges[0].challenge_id,
            assigned
        );
        response["niccolo_challenge"]["challenges"][0]["kind"] = json!("UNRECOGNIZED");
        assert!(parse(&response).is_err());
    }
}
