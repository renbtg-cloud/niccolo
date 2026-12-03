//! Source bounds derived from declarations and the text in a frozen cut.
use super::{FrozenArtifact, FrozenArtifactRepresentation, FrozenInputPacket, PacketError};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

const MAX_CITATION_CONTEXT_BYTES: usize = 24 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CitationContext {
    /// Zero-based index into this representation's cited_sources.
    pub citation_index: usize,
    pub cited_label_in_excerpt: bool,
    pub availability_in_cut: CitationAvailability,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matching_artifact_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub scope_note: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CitationAvailability {
    NoMatchingTextSupplied,
    OnlyCitingArtifactMatches,
    AmbiguousLabel,
    TruncatedCut,
    PartialTextSupplied,
    TextDeclaredComplete,
    TextOfUnknownCompletenessSupplied,
}

pub(crate) fn attach_citation_context(input: &mut FrozenInputPacket) -> Result<(), PacketError> {
    if !input.artifact_representations.iter().any(|piece| {
        piece
            .source_attribution
            .as_ref()
            .is_some_and(|source| !source.cited_sources.is_empty())
    }) {
        return Ok(());
    }
    let contexts = contexts(
        &input.artifacts,
        &input.artifact_representations,
        input.artifact_packet_truncated,
    );
    let mut remaining_bytes = MAX_CITATION_CONTEXT_BYTES;
    for (representation, context) in input.artifact_representations.iter_mut().zip(contexts) {
        if let Some(source) = &mut representation.source_attribution {
            source.citation_context.clear();
            for item in context {
                let bytes = serde_json::to_vec(&item)?.len() + 1;
                if bytes > remaining_bytes {
                    break;
                }
                remaining_bytes -= bytes;
                source.citation_context.push(item);
            }
        }
    }
    Ok(())
}

fn contexts(
    artifacts: &[FrozenArtifact],
    representations: &[FrozenArtifactRepresentation],
    truncated: bool,
) -> Vec<Vec<CitationContext>> {
    let mut labels = BTreeMap::<&str, BTreeSet<Uuid>>::new();
    let mut coverage = BTreeMap::<Uuid, BTreeSet<&str>>::new();
    for artifact in artifacts {
        labels
            .entry(&artifact.label)
            .or_default()
            .insert(artifact.artifact_id);
    }
    for piece in representations {
        coverage
            .entry(piece.artifact_id)
            .or_default()
            .insert(&piece.completeness_status);
        if let Some(source) = &piece.source_attribution {
            for label in source.source_label.iter().chain(&source.citation_aliases) {
                labels.entry(label).or_default().insert(piece.artifact_id);
            }
        }
    }

    use CitationAvailability::*;
    representations
        .iter()
        .map(|piece| {
            piece
                .source_attribution
                .iter()
                .flat_map(|source| &source.cited_sources)
                .enumerate()
                .map(|(citation_index, label)| {
                    let matching_labels = labels.get(label.as_str());
                    let mut candidates = matching_labels
                        .into_iter()
                        .flatten()
                        .copied()
                        .filter(|id| *id != piece.artifact_id);
                    let identified = candidates.next();
                    let (availability_in_cut, matching_artifact_id) = if candidates.next().is_some()
                    {
                        (AmbiguousLabel, None)
                    } else if truncated {
                        (TruncatedCut, None)
                    } else if identified.is_none()
                        && matching_labels.is_some_and(|ids| ids.contains(&piece.artifact_id))
                    {
                        (OnlyCitingArtifactMatches, None)
                    } else if let Some(statuses) = identified.and_then(|id| coverage.get(&id)) {
                        let availability = if statuses.contains("COMPLETE") {
                            TextDeclaredComplete
                        } else if statuses.contains("PARTIAL") {
                            PartialTextSupplied
                        } else {
                            TextOfUnknownCompletenessSupplied
                        };
                        (availability, identified)
                    } else {
                        (NoMatchingTextSupplied, identified)
                    };
                    let source_label = piece.source_attribution.as_ref()
                        .and_then(|source| source.source_label.as_deref())
                        .unwrap_or("The source of this excerpt");
                    let scope = match availability_in_cut {
                        NoMatchingTextSupplied => "No separately identified text of the cited source is supplied in this cut. What it says and whether the reported information came from it remain open.",
                        PartialTextSupplied => "This cut supplies partial text of the identified cited source. Compare only the supplied words and leave the unseen context open.",
                        TextDeclaredComplete | TextOfUnknownCompletenessSupplied => "Text of the identified cited source is supplied in this cut. Verify what it says from that text.",
                        AmbiguousLabel | OnlyCitingArtifactMatches | TruncatedCut => "The citation alone leaves the identity or coverage of the cited source unresolved in this cut.",
                    };
                    CitationContext {
                        citation_index,
                        cited_label_in_excerpt: piece.content.contains(label.as_str()),
                        availability_in_cut,
                        matching_artifact_id,
                        scope_note: format!("{source_label} cites {label}. {scope}"),
                    }
                })
                .collect()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn piece(
        artifact_id: Uuid,
        label: &str,
        content: &str,
        aliases: &[&str],
        citations: &[&str],
    ) -> FrozenArtifactRepresentation {
        serde_json::from_value(json!({
            "artifact_id":artifact_id,"representation_id":Uuid::new_v4(),
            "representation_type":"HUMAN_TRANSCRIPTION","producer_type":"USER",
            "scope_locator":"paragraph","content":content,"completeness_status":"PARTIAL",
            "content_was_explicitly_supplied":true,"artifact_was_parsed":false,
            "representation_establishes_truth":false,
            "source_attribution":{
                "source_label":label,"written_by":[],"spoken_by":[],
                "cited_sources":citations,"citation_aliases":aliases
            }
        }))
        .unwrap()
    }

    #[test]
    fn the_same_citation_has_different_coverage_in_the_two_cuts() {
        use CitationAvailability::*;
        let report = piece(
            Uuid::new_v4(),
            "Circulated report",
            "Inspection passed. Source: Engineer's email.",
            &[],
            &["Engineer's email"],
        );
        let email_id = Uuid::new_v4();
        let email = piece(
            email_id,
            "Excerpt from the engineer's sent email",
            "The inspector has yet to sign off.",
            &["Engineer's email"],
            &[],
        );
        let only_report = contexts(&[], std::slice::from_ref(&report), false);
        assert_eq!(
            only_report[0][0].availability_in_cut,
            NoMatchingTextSupplied
        );
        assert!(only_report[0][0].cited_label_in_excerpt);
        assert!(only_report[0][0].scope_note.starts_with(
            "Circulated report cites Engineer's email. No separately identified text"
        ));
        let both = contexts(&[], &[report.clone(), email], false);
        assert_eq!(both[0][0].availability_in_cut, PartialTextSupplied);
        assert_eq!(both[0][0].matching_artifact_id, Some(email_id));
        assert!(both[0][0].scope_note.contains("supplies partial text"));
        assert!(both[1].is_empty());
        let truncated = contexts(&[], &[report], true);
        assert_eq!(truncated[0][0].availability_in_cut, TruncatedCut);
    }

    #[test]
    fn labels_do_not_resolve_ambiguous_or_self_references() {
        use CitationAvailability::*;
        let report = piece(
            Uuid::new_v4(),
            "Report",
            "See the appendix.",
            &[],
            &["Original", "Report"],
        );
        let first = piece(Uuid::new_v4(), "First", "Attachment A", &["Original"], &[]);
        let second = piece(Uuid::new_v4(), "Second", "Attachment B", &["Original"], &[]);
        let facts = contexts(&[], &[report, first, second], false);
        assert_eq!(facts[0][0].availability_in_cut, AmbiguousLabel);
        assert!(!facts[0][0].cited_label_in_excerpt);
        assert_eq!(facts[0][1].availability_in_cut, OnlyCitingArtifactMatches);
    }
}
