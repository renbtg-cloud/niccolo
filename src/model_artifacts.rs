//! v0.601-v0.650: validated, atomic synthesis artifact ingestion.
//! A model response is recorded as analysis output/claims; recording does not establish truth.
use crate::analysis_structure::AnalysisScope;
use crate::analysis_workbench_support::{self, SupportLink};
use crate::reasoning_packet::FrozenInputPacket;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{PgPool, Postgres, Transaction};
use std::ops::Range;
use uuid::Uuid;

#[derive(Debug, thiserror::Error)]
pub enum ArtifactError {
    #[error("database unavailable: {0}")]
    Database(#[from] sqlx::Error),
    #[error("invalid synthesis artifact")]
    Invalid,
    #[error("restricted MVP hypotheses and assumptions must be authored by a human")]
    HumanAuthorshipRequired,
    #[error("synthesis cited a Workbench route outside the frozen usable support")]
    WorkbenchSupportUnavailable,
    #[error(
        "synthesis claim is missing a passage reference or cites material outside the supplied sources"
    )]
    RepresentationPassageUnavailable,
    #[error("artifact replay conflicts with stored analysis")]
    Conflict,
    #[error("serialization failed: {0}")]
    Serialization(#[from] serde_json::Error),
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArtifactClaim {
    pub claim_id: Uuid,
    pub ordinal: i32,
    pub kind: String,
    pub text: String,
    pub qualification: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArtifactSourceLink {
    pub claim_id: Uuid,
    pub evidence_id: Uuid,
    pub relation: String,
}
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArtifactRepresentationLink {
    pub claim_id: Uuid,
    pub representation_id: Uuid,
    pub excerpt: String,
    pub relation: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepresentationPassage {
    pub claim_id: Uuid,
    pub artifact_id: Uuid,
    pub representation_id: Uuid,
    pub source_label: String,
    pub scope_locator: String,
    pub excerpt: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_byte: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_byte: Option<usize>,
    pub relation: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_reason: Option<PassagePendingReason>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PassagePendingReason {
    NoMatch,
    AmbiguousMatch,
    ExcerptTooLong,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArtifactContextLink {
    pub claim_id: Uuid,
    pub contribution_id: Uuid,
    pub relation: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArtifactAssumption {
    pub assumption_id: Uuid,
    pub claim_id: Option<Uuid>,
    pub statement: String,
    pub basis_note: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArtifactAlternative {
    pub alternative_id: Uuid,
    pub claim_id: Uuid,
    pub text: String,
    pub rationale: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArtifactGap {
    pub gap_id: Uuid,
    pub claim_id: Option<Uuid>,
    pub description: String,
    pub requested_source_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_target: Option<crate::human_agency::GapSourceTarget>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArtifactClarification {
    pub question_id: Uuid,
    pub text: String,
    pub reason: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SynthesisArtifact {
    pub answer_text: String,
    pub coverage_note: String,
    #[serde(default)]
    pub claims: Vec<ArtifactClaim>,
    #[serde(default)]
    pub source_links: Vec<ArtifactSourceLink>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub representation_links: Vec<ArtifactRepresentationLink>,
    #[serde(default)]
    pub context_links: Vec<ArtifactContextLink>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub workbench_support_links: Vec<SupportLink>,
    #[serde(default)]
    pub assumptions: Vec<ArtifactAssumption>,
    #[serde(default)]
    pub alternatives: Vec<ArtifactAlternative>,
    #[serde(default)]
    pub evidence_gaps: Vec<ArtifactGap>,
    #[serde(default)]
    pub clarifications: Vec<ArtifactClarification>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppliedArtifact {
    pub claim_count: usize,
    pub source_link_count: usize,
    pub context_link_count: usize,
    pub assumption_count: usize,
    pub alternative_count: usize,
    pub evidence_gap_count: usize,
    pub clarification_count: usize,
    pub replayed: bool,
    pub recorded_output_is_truth: bool,
}
fn valid_text(s: &str, max: usize) -> bool {
    !s.trim().is_empty() && s.len() <= max && !s.contains('\0')
}
fn valid_kind(s: &str) -> bool {
    matches!(
        s,
        "OBSERVATION" | "INFERENCE" | "POSSIBILITY" | "RECOMMENDATION" | "UNCERTAINTY"
    )
}
fn validate(a: &SynthesisArtifact) -> Result<(), ArtifactError> {
    if !valid_text(&a.answer_text, 1024 * 1024) || !valid_text(&a.coverage_note, 64 * 1024) {
        return Err(ArtifactError::Invalid);
    }
    if a.claims.len() > 256
        || a.source_links.len() > 512
        || a.representation_links.len() > 512
        || a.context_links.len() > 512
        || a.workbench_support_links.len() > 512
        || a.assumptions.len() > 128
        || a.alternatives.len() > 128
        || a.evidence_gaps.len() > 128
        || a.clarifications.len() > 64
    {
        return Err(ArtifactError::Invalid);
    }
    let mut ord = std::collections::BTreeSet::new();
    let mut ids = std::collections::BTreeSet::new();
    for c in &a.claims {
        if c.ordinal < 1
            || !valid_kind(&c.kind)
            || !valid_text(&c.text, 8192)
            || c.qualification
                .as_ref()
                .is_some_and(|q| !valid_text(q, 4096))
            || !ord.insert(c.ordinal)
            || !ids.insert(c.claim_id)
        {
            return Err(ArtifactError::Invalid);
        }
    }
    let claim_ids: std::collections::BTreeSet<Uuid> =
        a.claims.iter().map(|claim| claim.claim_id).collect();
    let mut workbench_links = std::collections::BTreeSet::new();
    for link in &a.workbench_support_links {
        if !claim_ids.contains(&link.claim_id) || !workbench_links.insert(link) {
            return Err(ArtifactError::Invalid);
        }
    }
    let mut source_links = std::collections::BTreeSet::new();
    for link in &a.source_links {
        if !claim_ids.contains(&link.claim_id)
            || !matches!(
                link.relation.as_str(),
                "SUPPORTS_AS_USED" | "CONTRADICTS_AS_USED" | "CONTEXT_ONLY"
            )
            || !source_links.insert((link.claim_id, link.evidence_id, link.relation.clone()))
        {
            return Err(ArtifactError::Invalid);
        }
    }
    let mut passages = std::collections::BTreeSet::new();
    for link in &a.representation_links {
        if !claim_ids.contains(&link.claim_id)
            || !valid_text(&link.excerpt, 4096)
            || !matches!(
                link.relation.as_str(),
                "SUPPORTS_AS_USED" | "CONTRADICTS_AS_USED" | "CONTEXT_ONLY"
            )
            || !passages.insert(link)
        {
            return Err(ArtifactError::Invalid);
        }
    }
    let mut context_links = std::collections::BTreeSet::new();
    for link in &a.context_links {
        if !claim_ids.contains(&link.claim_id)
            || !matches!(
                link.relation.as_str(),
                "INFORMS" | "QUALIFIES" | "CONFLICTS_WITH_REPORTED_CONTEXT"
            )
            || !context_links.insert((link.claim_id, link.contribution_id, link.relation.clone()))
        {
            return Err(ArtifactError::Invalid);
        }
    }
    let mut a_ids = std::collections::BTreeSet::new();
    for x in &a.assumptions {
        if !a_ids.insert(x.assumption_id)
            || !valid_text(&x.statement, 4096)
            || !valid_text(&x.basis_note, 4096)
        {
            return Err(ArtifactError::Invalid);
        }
    }
    let mut alt_ids = std::collections::BTreeSet::new();
    for x in &a.alternatives {
        if !alt_ids.insert(x.alternative_id)
            || !valid_text(&x.text, 4096)
            || !valid_text(&x.rationale, 4096)
        {
            return Err(ArtifactError::Invalid);
        }
    }
    let mut gap_ids = std::collections::BTreeSet::new();
    for x in &a.evidence_gaps {
        if !gap_ids.insert(x.gap_id)
            || !valid_text(&x.description, 4096)
            || x.requested_source_kind
                .as_ref()
                .is_some_and(|v| v.trim().is_empty() || v.len() > 256)
        {
            return Err(ArtifactError::Invalid);
        }
    }
    let mut q_ids = std::collections::BTreeSet::new();
    for x in &a.clarifications {
        if !q_ids.insert(x.question_id)
            || !valid_text(&x.text, 4096)
            || !valid_text(&x.reason, 2048)
        {
            return Err(ArtifactError::Invalid);
        }
    }
    Ok(())
}

/// Reject synthesis fields that would let a model author hypotheses, what-if
/// assumptions, or candidate possibilities in the restricted MVP.
///
/// Historical artifact structures remain readable for compatibility. The
/// active model runtime calls this stricter boundary before any persistence.
pub fn validate_restricted_mvp_authorship(
    artifact: &SynthesisArtifact,
) -> Result<(), ArtifactError> {
    if !artifact.assumptions.is_empty()
        || !artifact.alternatives.is_empty()
        || artifact
            .claims
            .iter()
            .any(|claim| claim.kind == "POSSIBILITY")
    {
        return Err(ArtifactError::HumanAuthorshipRequired);
    }
    Ok(())
}
async fn scoped(pool: &PgPool, w: Uuid) -> Result<Transaction<'_, Postgres>, ArtifactError> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL READ COMMITTED")
        .execute(&mut *tx)
        .await?;
    let privileged: bool = sqlx::query_scalar(
        "SELECT rolsuper OR rolbypassrls FROM pg_roles WHERE rolname=current_user",
    )
    .fetch_one(&mut *tx)
    .await?;
    if privileged {
        return Err(ArtifactError::Invalid);
    }
    let _: String = sqlx::query_scalar("SELECT set_config('niccolo.workspace_id',$1,true)")
        .bind(w.to_string())
        .fetch_one(&mut *tx)
        .await?;
    crate::authz::bind_auth_digest(&mut tx).await?;
    Ok(tx)
}
pub fn parse(response: &Value) -> Result<Option<SynthesisArtifact>, ArtifactError> {
    let Some(v) = response.get("niccolo_artifact") else {
        return Ok(None);
    };
    let a: SynthesisArtifact = serde_json::from_value(v.clone())?;
    validate(&a)?;
    Ok(Some(a))
}

fn unique_passage(content: &str, quote: &str) -> Result<Range<usize>, PassagePendingReason> {
    use PassagePendingReason::{AmbiguousMatch, NoMatch};
    let first_char = quote.chars().next().ok_or(NoMatch)?;
    let start = content.find(quote).ok_or(NoMatch)?;
    if content[start + first_char.len_utf8()..].contains(quote) {
        return Err(AmbiguousMatch);
    }
    Ok(start..start + quote.len())
}

fn passage_range(content: &str, quote: &str) -> Result<Range<usize>, PassagePendingReason> {
    match unique_passage(content, quote) {
        Err(PassagePendingReason::NoMatch) => (),
        result => return result,
    }

    // Collapse each whitespace run to one space and keep a mapping back to
    // the byte positions in the unmodified representation.
    let mut normalized = String::new();
    let mut offsets = Vec::new();
    let mut end: usize = 0;
    for word in content.split_whitespace() {
        if !normalized.is_empty() {
            normalized.push(' ');
            offsets.push(end);
        }
        let remaining = &content[end..];
        let start = end + remaining.len() - remaining.trim_start().len();
        end = start + word.len();
        normalized.push_str(word);
        offsets.extend(start..end);
    }
    let needle = quote.split_whitespace().collect::<Vec<_>>().join(" ");
    let matched = unique_passage(&normalized, &needle)?;
    let range = offsets[matched.start]..offsets[matched.end - 1] + 1;
    if range.len() > 4096 {
        return Err(PassagePendingReason::ExcerptTooLong);
    }
    Ok(range)
}

pub(crate) fn validate_presented_references(
    artifact: &SynthesisArtifact,
    input: &FrozenInputPacket,
) -> Result<(), ArtifactError> {
    if artifact.representation_links.iter().any(|link| {
        !input
            .artifact_representations
            .iter()
            .any(|source| source.representation_id == link.representation_id)
    }) {
        return Err(ArtifactError::RepresentationPassageUnavailable);
    }
    if crate::agentic_response::requires_representation_passages(input)
        && artifact.claims.iter().any(|claim| {
            !artifact
                .representation_links
                .iter()
                .any(|link| link.claim_id == claim.claim_id)
        })
    {
        return Err(ArtifactError::RepresentationPassageUnavailable);
    }
    Ok(())
}

async fn representation_passages_in(
    tx: &mut Transaction<'_, Postgres>,
    scope: AnalysisScope,
    links: &[ArtifactRepresentationLink],
) -> Result<Vec<RepresentationPassage>, ArtifactError> {
    if links.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<Uuid> = links.iter().map(|link| link.representation_id).collect();
    let rows: Vec<(Uuid, Uuid, String, String, String)> = sqlx::query_as(
        "SELECT r.representation_id,r.artifact_id,a.label,r.scope_locator,r.content
         FROM niccolo.situation_analysis_snapshots s
         JOIN niccolo.situation_revision_artifact_representations rr
           ON (rr.workspace_id,rr.situation_id,rr.revision)=(s.workspace_id,s.situation_id,s.input_revision)
         JOIN niccolo.situation_artifact_representations r
           ON (r.workspace_id,r.situation_id,r.representation_id)=(rr.workspace_id,rr.situation_id,rr.representation_id)
         JOIN niccolo.artifacts a ON (a.workspace_id,a.artifact_id)=(r.workspace_id,r.artifact_id)
         WHERE (s.workspace_id,s.situation_id,s.analysis_id)=($1,$2,$3)
           AND rr.representation_id=ANY($4)",
    )
    .bind(scope.workspace)
    .bind(scope.situation)
    .bind(scope.analysis)
    .bind(&ids)
    .fetch_all(&mut **tx)
    .await?;
    let mut links = links.to_vec();
    links.sort_unstable();
    links
        .into_iter()
        .map(|link| {
            let (_, artifact_id, label, locator, content) = rows
                .iter()
                .find(|(id, ..)| *id == link.representation_id)
                .ok_or(ArtifactError::RepresentationPassageUnavailable)?;
            let (excerpt, start_byte, end_byte, pending_reason) =
                match passage_range(content, &link.excerpt) {
                    Ok(range) => (
                        content[range.clone()].to_owned(),
                        Some(range.start),
                        Some(range.end),
                        None,
                    ),
                    Err(reason) => (link.excerpt, None, None, Some(reason)),
                };
            Ok(RepresentationPassage {
                claim_id: link.claim_id,
                artifact_id: *artifact_id,
                representation_id: link.representation_id,
                source_label: label.clone(),
                scope_locator: locator.clone(),
                end_byte,
                excerpt,
                start_byte,
                relation: link.relation,
                pending_reason,
            })
        })
        .collect()
}

pub async fn apply(
    pool: &PgPool,
    scope: AnalysisScope,
    actor: Uuid,
    artifact: &SynthesisArtifact,
) -> Result<AppliedArtifact, ArtifactError> {
    validate(artifact)?;
    let mut tx = scoped(pool, scope.workspace).await?;
    let mut workbench_support_links = artifact.workbench_support_links.clone();
    workbench_support_links.sort_unstable();
    if !workbench_support_links.is_empty() {
        let basis = analysis_workbench_support::read_in(&mut tx, scope)
            .await?
            .ok_or(ArtifactError::WorkbenchSupportUnavailable)?;
        if !workbench_support_links
            .iter()
            .all(|link| basis.allows(link))
        {
            return Err(ArtifactError::WorkbenchSupportUnavailable);
        }
    }
    let links_json = serde_json::to_string(&workbench_support_links)?;
    let passages = sqlx::types::Json(
        representation_passages_in(&mut tx, scope, &artifact.representation_links).await?,
    );
    let inserted=sqlx::query("INSERT INTO niccolo.situation_analysis_outputs(workspace_id,situation_id,analysis_id,answer_text,coverage_note,published_by_principal_id,workbench_support_links,claim_representation_passages) VALUES($1,$2,$3,$4,$5,$6,$7::text::jsonb,$8) ON CONFLICT DO NOTHING")
  .bind(scope.workspace).bind(scope.situation).bind(scope.analysis).bind(artifact.answer_text.trim()).bind(artifact.coverage_note.trim()).bind(actor).bind(&links_json).bind(&passages).execute(&mut *tx).await?.rows_affected()==1;
    let stored:Option<(String,String,Uuid,bool)>=sqlx::query_as("SELECT answer_text,coverage_note,published_by_principal_id,workbench_support_links=$4::text::jsonb AND claim_representation_passages=$5 FROM niccolo.situation_analysis_outputs WHERE workspace_id=$1 AND situation_id=$2 AND analysis_id=$3").bind(scope.workspace).bind(scope.situation).bind(scope.analysis).bind(&links_json).bind(&passages).fetch_optional(&mut *tx).await?;
    if stored
        != Some((
            artifact.answer_text.trim().into(),
            artifact.coverage_note.trim().into(),
            actor,
            true,
        ))
    {
        return Err(ArtifactError::Conflict);
    }
    for c in &artifact.claims {
        sqlx::query("INSERT INTO niccolo.situation_analysis_claims(workspace_id,situation_id,analysis_id,claim_id,ordinal,claim_kind,claim_text,qualification,created_by_principal_id) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9) ON CONFLICT DO NOTHING")
    .bind(scope.workspace).bind(scope.situation).bind(scope.analysis).bind(c.claim_id).bind(c.ordinal).bind(&c.kind).bind(c.text.trim()).bind(c.qualification.as_deref().map(str::trim)).bind(actor).execute(&mut *tx).await?;
        let row:Option<(i32,String,String,Option<String>,Uuid)>=sqlx::query_as("SELECT ordinal,claim_kind,claim_text,qualification,created_by_principal_id FROM niccolo.situation_analysis_claims WHERE workspace_id=$1 AND situation_id=$2 AND analysis_id=$3 AND claim_id=$4").bind(scope.workspace).bind(scope.situation).bind(scope.analysis).bind(c.claim_id).fetch_optional(&mut *tx).await?;
        if row
            != Some((
                c.ordinal,
                c.kind.clone(),
                c.text.trim().into(),
                c.qualification.as_deref().map(str::trim).map(str::to_owned),
                actor,
            ))
        {
            return Err(ArtifactError::Conflict);
        }
    }
    for link in &artifact.source_links {
        sqlx::query("INSERT INTO niccolo.situation_analysis_claim_fragments(workspace_id,situation_id,analysis_id,claim_id,evidence_id,relation,recorded_by_principal_id) VALUES($1,$2,$3,$4,$5,$6,$7) ON CONFLICT DO NOTHING")
            .bind(scope.workspace)
            .bind(scope.situation)
            .bind(scope.analysis)
            .bind(link.claim_id)
            .bind(link.evidence_id)
            .bind(&link.relation)
            .bind(actor)
            .execute(&mut *tx)
            .await?;
        let stored: Option<Uuid> = sqlx::query_scalar(
            "SELECT recorded_by_principal_id FROM niccolo.situation_analysis_claim_fragments WHERE workspace_id=$1 AND situation_id=$2 AND analysis_id=$3 AND claim_id=$4 AND evidence_id=$5 AND relation=$6",
        )
        .bind(scope.workspace)
        .bind(scope.situation)
        .bind(scope.analysis)
        .bind(link.claim_id)
        .bind(link.evidence_id)
        .bind(&link.relation)
        .fetch_optional(&mut *tx)
        .await?;
        if stored != Some(actor) {
            return Err(ArtifactError::Conflict);
        }
    }
    for link in &artifact.context_links {
        sqlx::query("INSERT INTO niccolo.situation_analysis_claim_contributions(workspace_id,situation_id,analysis_id,claim_id,contribution_id,relation,recorded_by_principal_id) VALUES($1,$2,$3,$4,$5,$6,$7) ON CONFLICT DO NOTHING")
            .bind(scope.workspace)
            .bind(scope.situation)
            .bind(scope.analysis)
            .bind(link.claim_id)
            .bind(link.contribution_id)
            .bind(&link.relation)
            .bind(actor)
            .execute(&mut *tx)
            .await?;
        let stored: Option<Uuid> = sqlx::query_scalar(
            "SELECT recorded_by_principal_id FROM niccolo.situation_analysis_claim_contributions WHERE workspace_id=$1 AND situation_id=$2 AND analysis_id=$3 AND claim_id=$4 AND contribution_id=$5 AND relation=$6",
        )
        .bind(scope.workspace)
        .bind(scope.situation)
        .bind(scope.analysis)
        .bind(link.claim_id)
        .bind(link.contribution_id)
        .bind(&link.relation)
        .fetch_optional(&mut *tx)
        .await?;
        if stored != Some(actor) {
            return Err(ArtifactError::Conflict);
        }
    }
    for a in &artifact.assumptions {
        sqlx::query("INSERT INTO niccolo.situation_analysis_assumptions(workspace_id,situation_id,analysis_id,assumption_id,claim_id,statement,basis_note,recorded_by_principal_id) VALUES($1,$2,$3,$4,$5,$6,$7,$8) ON CONFLICT DO NOTHING")
    .bind(scope.workspace).bind(scope.situation).bind(scope.analysis).bind(a.assumption_id).bind(a.claim_id).bind(a.statement.trim()).bind(a.basis_note.trim()).bind(actor).execute(&mut *tx).await?;
        let row:Option<(Option<Uuid>,String,String,Uuid)>=sqlx::query_as("SELECT claim_id,statement,basis_note,recorded_by_principal_id FROM niccolo.situation_analysis_assumptions WHERE workspace_id=$1 AND situation_id=$2 AND analysis_id=$3 AND assumption_id=$4").bind(scope.workspace).bind(scope.situation).bind(scope.analysis).bind(a.assumption_id).fetch_optional(&mut *tx).await?;
        if row
            != Some((
                a.claim_id,
                a.statement.trim().into(),
                a.basis_note.trim().into(),
                actor,
            ))
        {
            return Err(ArtifactError::Conflict);
        }
    }
    for a in &artifact.alternatives {
        sqlx::query("INSERT INTO niccolo.situation_analysis_claim_alternatives(workspace_id,situation_id,analysis_id,claim_id,alternative_id,alternative_text,rationale,recorded_by_principal_id) VALUES($1,$2,$3,$4,$5,$6,$7,$8) ON CONFLICT DO NOTHING")
    .bind(scope.workspace).bind(scope.situation).bind(scope.analysis).bind(a.claim_id).bind(a.alternative_id).bind(a.text.trim()).bind(a.rationale.trim()).bind(actor).execute(&mut *tx).await?;
        let row:Option<(String,String,Uuid)>=sqlx::query_as("SELECT alternative_text,rationale,recorded_by_principal_id FROM niccolo.situation_analysis_claim_alternatives WHERE workspace_id=$1 AND situation_id=$2 AND analysis_id=$3 AND claim_id=$4 AND alternative_id=$5").bind(scope.workspace).bind(scope.situation).bind(scope.analysis).bind(a.claim_id).bind(a.alternative_id).fetch_optional(&mut *tx).await?;
        if row != Some((a.text.trim().into(), a.rationale.trim().into(), actor)) {
            return Err(ArtifactError::Conflict);
        }
    }
    for g in &artifact.evidence_gaps {
        let target = g.source_target.map(sqlx::types::Json);
        sqlx::query("INSERT INTO niccolo.situation_analysis_evidence_gaps(workspace_id,situation_id,analysis_id,gap_id,claim_id,description,requested_source_kind,recorded_by_principal_id,source_target) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9) ON CONFLICT DO NOTHING")
    .bind(scope.workspace).bind(scope.situation).bind(scope.analysis).bind(g.gap_id).bind(g.claim_id).bind(g.description.trim()).bind(g.requested_source_kind.as_deref().map(str::trim)).bind(actor).bind(&target).execute(&mut *tx).await?;
        let row=sqlx::query_as("SELECT claim_id,description,requested_source_kind,recorded_by_principal_id,source_target FROM niccolo.situation_analysis_evidence_gaps WHERE workspace_id=$1 AND situation_id=$2 AND analysis_id=$3 AND gap_id=$4").bind(scope.workspace).bind(scope.situation).bind(scope.analysis).bind(g.gap_id).fetch_optional(&mut *tx).await?;
        if row
            != Some((
                g.claim_id,
                g.description.trim().to_owned(),
                g.requested_source_kind
                    .as_deref()
                    .map(str::trim)
                    .map(str::to_owned),
                actor,
                target,
            ))
        {
            return Err(ArtifactError::Conflict);
        }
    }
    for q in &artifact.clarifications {
        sqlx::query("INSERT INTO niccolo.investigative_questions(workspace_id,question_id,question) VALUES($1,$2,$3) ON CONFLICT DO NOTHING").bind(scope.workspace).bind(q.question_id).bind(q.text.trim()).execute(&mut *tx).await?;
        let question:Option<String>=sqlx::query_scalar("SELECT question FROM niccolo.investigative_questions WHERE workspace_id=$1 AND question_id=$2").bind(scope.workspace).bind(q.question_id).fetch_optional(&mut *tx).await?;
        if question.as_deref() != Some(q.text.trim()) {
            return Err(ArtifactError::Conflict);
        }
        sqlx::query("INSERT INTO niccolo.situation_analysis_clarification_questions(workspace_id,situation_id,analysis_id,question_id,reason,proposed_by_principal_id) VALUES($1,$2,$3,$4,$5,$6) ON CONFLICT DO NOTHING").bind(scope.workspace).bind(scope.situation).bind(scope.analysis).bind(q.question_id).bind(q.reason.trim()).bind(actor).execute(&mut *tx).await?;
        let row:Option<(String,Uuid)>=sqlx::query_as("SELECT reason,proposed_by_principal_id FROM niccolo.situation_analysis_clarification_questions WHERE workspace_id=$1 AND situation_id=$2 AND analysis_id=$3 AND question_id=$4").bind(scope.workspace).bind(scope.situation).bind(scope.analysis).bind(q.question_id).fetch_optional(&mut *tx).await?;
        if row != Some((q.reason.trim().into(), actor)) {
            return Err(ArtifactError::Conflict);
        }
    }
    tx.commit().await?;
    Ok(AppliedArtifact {
        claim_count: artifact.claims.len(),
        source_link_count: artifact.source_links.len(),
        context_link_count: artifact.context_links.len(),
        assumption_count: artifact.assumptions.len(),
        alternative_count: artifact.alternatives.len(),
        evidence_gap_count: artifact.evidence_gaps.len(),
        clarification_count: artifact.clarifications.len(),
        replayed: !inserted,
        recorded_output_is_truth: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_passages_require_a_unique_verbatim_match_and_use_utf8_offsets() {
        let content = "Ruth escreveu: condição necessária.";
        let quote = "condição necessária";
        assert_eq!(&content[passage_range(content, quote).unwrap()], quote);
        assert_eq!(
            passage_range(content, "condicao necessaria"),
            Err(PassagePendingReason::NoMatch)
        );
        assert_eq!(
            passage_range("ééé", "éé"),
            Err(PassagePendingReason::AmbiguousMatch)
        );
    }

    #[test]
    fn whitespace_only_recovery_keeps_the_original_utf8_offsets() {
        let source = "  Pedreira — visita concluída.\r\n\tCertificado enviado. \n";
        let range = passage_range(source, "visita concluída. Certificado enviado.").unwrap();
        assert_eq!(
            &source[range],
            "visita concluída.\r\n\tCertificado enviado."
        );
        let repeated =
            "visita concluída.\nCertificado enviado. visita concluída.\tCertificado enviado.";
        assert_eq!(
            passage_range(repeated, "visita concluída. Certificado enviado."),
            Err(PassagePendingReason::AmbiguousMatch)
        );
        assert_eq!(
            passage_range(source, "visita concluída. Certificado assinado."),
            Err(PassagePendingReason::NoMatch)
        );
    }

    fn base_artifact() -> SynthesisArtifact {
        SynthesisArtifact {
            answer_text: "Provisional analysis".into(),
            coverage_note: "No parser used".into(),
            claims: vec![],
            source_links: vec![],
            representation_links: vec![],
            context_links: vec![],
            workbench_support_links: vec![],
            assumptions: vec![],
            alternatives: vec![],
            evidence_gaps: vec![],
            clarifications: vec![],
        }
    }

    #[test]
    fn restricted_synthesis_cannot_smuggle_model_hypotheses_or_assumptions() {
        let claim_id = Uuid::new_v4();
        let mut assumption = base_artifact();
        assumption.assumptions.push(ArtifactAssumption {
            assumption_id: Uuid::new_v4(),
            claim_id: None,
            statement: "What if the person was present?".into(),
            basis_note: "Invented by the model".into(),
        });
        let mut alternative = base_artifact();
        alternative.alternatives.push(ArtifactAlternative {
            alternative_id: Uuid::new_v4(),
            claim_id,
            text: "Another invented explanation".into(),
            rationale: "Model-generated".into(),
        });
        let mut possibility = base_artifact();
        possibility.claims.push(ArtifactClaim {
            claim_id,
            ordinal: 1,
            kind: "POSSIBILITY".into(),
            text: "An invented possibility".into(),
            qualification: Some("Still not human-authored".into()),
        });
        for artifact in [assumption, alternative, possibility] {
            assert!(matches!(
                validate_restricted_mvp_authorship(&artifact),
                Err(ArtifactError::HumanAuthorshipRequired)
            ));
        }
        let mut inference = base_artifact();
        inference.claims.push(ArtifactClaim {
            claim_id,
            ordinal: 1,
            kind: "INFERENCE".into(),
            text: "This follows from the explicitly authored structure".into(),
            qualification: Some("Analysis, not a new hypothesis".into()),
        });
        validate_restricted_mvp_authorship(&inference).unwrap();
    }
}
