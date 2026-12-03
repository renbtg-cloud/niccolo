//! Parser-free MVP artifact registry.
//!
//! These operations record external identities and explicit human epistemic
//! material. They never dereference a locator, accept source bytes, or invoke a
//! modality parser.
use serde::{Deserialize, Serialize};
use sqlx::types::Json;
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

#[path = "artifact_relationship_catalog.rs"]
pub mod relationship_catalog;
#[path = "artifact_relationship_history.rs"]
pub mod relationship_history;
#[path = "artifact_representation_catalog.rs"]
pub mod representation_catalog;
#[path = "artifact_representation_transfer.rs"]
pub mod representation_transfer;
#[path = "artifact_storage_access.rs"]
pub mod storage_access;

#[derive(Debug, thiserror::Error)]
pub enum ArtifactError {
    #[error("database unavailable: {0}")]
    Database(#[from] sqlx::Error),
    #[error("privileged SQL login prohibited")]
    Privileged,
    #[error("invalid artifact input")]
    Invalid,
    #[error("artifact replay conflicts with the stored record")]
    Conflict,
    #[error("artifact is not attached to this Situation")]
    Invisible,
    #[error("artifact read model exceeds the MVP bound")]
    Limit,
}

async fn scoped(
    pool: &PgPool,
    workspace: Uuid,
    read_only: bool,
) -> Result<Transaction<'_, Postgres>, ArtifactError> {
    let mut tx = pool.begin().await?;
    sqlx::query(if read_only {
        "SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY"
    } else {
        "SET TRANSACTION ISOLATION LEVEL READ COMMITTED"
    })
    .execute(&mut *tx)
    .await?;
    let privileged: bool = sqlx::query_scalar(
        "SELECT rolsuper OR rolbypassrls FROM pg_roles WHERE rolname=current_user",
    )
    .fetch_one(&mut *tx)
    .await?;
    if privileged {
        return Err(ArtifactError::Privileged);
    }
    let _: String = sqlx::query_scalar("SELECT set_config('niccolo.workspace_id',$1,true)")
        .bind(workspace.to_string())
        .fetch_one(&mut *tx)
        .await?;
    crate::authz::bind_auth_digest(&mut tx).await?;
    Ok(tx)
}

async fn lock_situation(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
) -> Result<(), ArtifactError> {
    sqlx::query_scalar::<_, i64>(
        "SELECT current_revision FROM niccolo.situations
         WHERE workspace_id=$1 AND situation_id=$2 FOR NO KEY UPDATE",
    )
    .bind(workspace)
    .bind(situation)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(ArtifactError::Invisible)?;
    Ok(())
}

async fn checkpoint(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    actor: Uuid,
    cause: &'static str,
) -> Result<(), ArtifactError> {
    use crate::situation_store::SituationStoreError;
    crate::situation_store::checkpoint(tx, workspace, situation, actor, cause)
        .await
        .map(|_| ())
        .map_err(|error| match error {
            SituationStoreError::Database(error) => ArtifactError::Database(error),
            SituationStoreError::Privileged => ArtifactError::Privileged,
            SituationStoreError::Invalid => ArtifactError::Invalid,
            SituationStoreError::Conflict | SituationStoreError::Inactive => {
                ArtifactError::Conflict
            }
            SituationStoreError::Invisible => ArtifactError::Invisible,
        })
}

fn one_line(value: &str, max: usize) -> bool {
    !value.trim().is_empty() && value.len() <= max && !value.chars().any(char::is_control)
}

type StoredArtifact = (
    String,
    String,
    Option<String>,
    Option<i64>,
    Option<String>,
    Uuid,
);
type ArtifactRow = (
    Uuid,
    String,
    String,
    Option<String>,
    Option<i64>,
    Option<String>,
    Uuid,
    String,
);
type StorageReferenceRow = (
    Uuid,
    Uuid,
    String,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    String,
    String,
    Option<String>,
    Uuid,
    String,
);
type RepresentationRow = (
    Uuid,
    Uuid,
    String,
    String,
    Option<String>,
    Option<String>,
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    Option<Json<SourceAttribution>>,
    Uuid,
    String,
);
type RelationshipRow = (
    Uuid,
    Uuid,
    Uuid,
    Option<Uuid>,
    Option<Uuid>,
    String,
    Option<String>,
    Uuid,
    String,
);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArtifactInput {
    pub artifact_id: Uuid,
    pub artifact_type: String,
    pub label: String,
    pub declared_mime_type: Option<String>,
    pub declared_byte_length: Option<i64>,
    pub declared_sha256: Option<String>,
    pub recorded_by: Uuid,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactView {
    pub artifact_id: Uuid,
    pub artifact_type: String,
    pub label: String,
    pub declared_mime_type: Option<String>,
    pub declared_byte_length: Option<i64>,
    pub declared_sha256: Option<String>,
    pub recorded_by: Uuid,
    pub recorded_at: String,
    pub source_bytes_stored: bool,
    pub artifact_was_inspected: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageReferenceView {
    pub artifact_id: Uuid,
    pub storage_reference_id: Uuid,
    pub storage_type: String,
    pub locator: String,
    pub provider: Option<String>,
    pub environment_label: Option<String>,
    pub resolver_profile: Option<String>,
    pub notes: Option<String>,
    pub access_status: String,
    pub access_status_basis: String,
    pub access_note: Option<String>,
    pub recorded_by: Uuid,
    pub recorded_at: String,
    pub locator_was_dereferenced: bool,
}

impl From<StorageReferenceRow> for StorageReferenceView {
    fn from(row: StorageReferenceRow) -> Self {
        let (
            artifact_id,
            storage_reference_id,
            storage_type,
            locator,
            provider,
            environment_label,
            resolver_profile,
            notes,
            access_status,
            access_status_basis,
            access_note,
            recorded_by,
            recorded_at,
        ) = row;
        Self {
            artifact_id,
            storage_reference_id,
            storage_type,
            locator,
            provider,
            environment_label,
            resolver_profile,
            notes,
            access_status,
            access_status_basis,
            access_note,
            recorded_by,
            recorded_at,
            locator_was_dereferenced: false,
        }
    }
}

/// Human declarations about the source represented by the supplied excerpt.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceAttribution {
    #[serde(default)]
    pub written_by: Vec<String>,
    #[serde(default)]
    pub spoken_by: Vec<String>,
    #[serde(default)]
    pub cited_sources: Vec<String>,
    /// Other labels explicitly declared to identify this source.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub citation_aliases: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepresentationView {
    pub artifact_id: Uuid,
    pub representation_id: Uuid,
    pub representation_type: String,
    pub producer_type: String,
    pub producer_label: Option<String>,
    pub production_method: Option<String>,
    pub scope_locator: String,
    pub content: String,
    pub completeness_status: String,
    pub epistemic_qualification: Option<String>,
    pub limitations: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_attribution: Option<SourceAttribution>,
    pub recorded_by: Uuid,
    pub recorded_at: String,
    pub content_was_explicitly_supplied: bool,
    pub artifact_was_parsed: bool,
    pub representation_establishes_truth: bool,
}

impl From<RepresentationRow> for RepresentationView {
    fn from(row: RepresentationRow) -> Self {
        let (
            artifact_id,
            representation_id,
            representation_type,
            producer_type,
            producer_label,
            production_method,
            scope_locator,
            content,
            completeness_status,
            epistemic_qualification,
            limitations,
            source_attribution,
            recorded_by,
            recorded_at,
        ) = row;
        Self {
            artifact_id,
            representation_id,
            representation_type,
            producer_type,
            producer_label,
            production_method,
            scope_locator,
            content,
            completeness_status,
            epistemic_qualification,
            limitations,
            source_attribution: source_attribution.map(|Json(roles)| roles),
            recorded_by,
            recorded_at,
            content_was_explicitly_supplied: true,
            artifact_was_parsed: false,
            representation_establishes_truth: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactRelationshipView {
    pub relationship_id: Uuid,
    pub subject_artifact_id: Uuid,
    pub object_artifact_id: Uuid,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject_representation_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub object_representation_id: Option<Uuid>,
    pub relationship_type: String,
    pub qualification: Option<String>,
    pub recorded_by: Uuid,
    pub recorded_at: String,
    pub relationship_is_verified: bool,
}

impl From<RelationshipRow> for ArtifactRelationshipView {
    fn from(row: RelationshipRow) -> Self {
        let (
            relationship_id,
            subject_artifact_id,
            object_artifact_id,
            subject_representation_id,
            object_representation_id,
            relationship_type,
            qualification,
            recorded_by,
            recorded_at,
        ) = row;
        Self {
            relationship_id,
            subject_artifact_id,
            object_artifact_id,
            subject_representation_id,
            object_representation_id,
            relationship_type,
            qualification,
            recorded_by,
            recorded_at,
            relationship_is_verified: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SituationArtifactView {
    pub artifacts: Vec<ArtifactView>,
    pub storage_references: Vec<StorageReferenceView>,
    pub representations: Vec<RepresentationView>,
    pub relationships: Vec<ArtifactRelationshipView>,
    pub parser_free_mvp: bool,
    pub source_bytes_accepted: bool,
    pub locators_dereferenced: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StorageReferenceInput {
    pub storage_reference_id: Uuid,
    pub access_event_id: Uuid,
    pub storage_type: String,
    pub locator: String,
    pub provider: Option<String>,
    pub environment_label: Option<String>,
    pub resolver_profile: Option<String>,
    pub notes: Option<String>,
    pub access_status: String,
    pub access_note: Option<String>,
    pub recorded_by: Uuid,
}

type StoredReference = (
    String,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Uuid,
);
struct AccessEventInput<'a> {
    id: Uuid,
    status: &'a str,
    note: Option<&'a str>,
    recorded_by: Uuid,
}

type StoredAccessEvent = (String, String, Option<String>, Uuid);
type StoredRepresentation = (
    Uuid,
    String,
    String,
    Option<String>,
    Option<String>,
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    Option<Json<SourceAttribution>>,
    Uuid,
);
type StoredRelationship = (
    Uuid,
    Uuid,
    Option<Uuid>,
    Option<Uuid>,
    String,
    Option<String>,
    Uuid,
    Option<String>,
);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RepresentationInput {
    pub representation_id: Uuid,
    pub representation_type: String,
    pub producer_type: String,
    pub producer_label: Option<String>,
    pub production_method: Option<String>,
    pub scope_locator: String,
    pub content: String,
    pub completeness_status: String,
    pub epistemic_qualification: Option<String>,
    pub limitations: Option<String>,
    pub source_attribution: Option<SourceAttribution>,
    pub recorded_by: Uuid,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArtifactRelationshipInput {
    pub relationship_id: Uuid,
    pub subject_artifact_id: Uuid,
    pub object_artifact_id: Uuid,
    pub relationship_type: String,
    pub qualification: Option<String>,
    pub recorded_by: Uuid,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ArtifactRelationshipScope {
    pub subject_representation_id: Option<Uuid>,
    pub object_representation_id: Option<Uuid>,
}

fn valid_artifact(input: &ArtifactInput) -> bool {
    one_line(&input.artifact_type, 128)
        && one_line(&input.label, 1024)
        && input
            .declared_mime_type
            .as_deref()
            .is_none_or(|value| one_line(value, 255))
        && input.declared_byte_length.is_none_or(|value| value >= 0)
        && input.declared_sha256.as_deref().is_none_or(|value| {
            value.len() == 64
                && value
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        })
}

fn valid_optional(value: Option<&str>, max: usize, one_line_only: bool) -> bool {
    value.is_none_or(|value| {
        !value.trim().is_empty()
            && value.len() <= max
            && !value.contains('\0')
            && (!one_line_only || !value.chars().any(char::is_control))
    })
}

fn contains_durable_credential(locator: &str) -> bool {
    let lower = locator.to_ascii_lowercase();
    let Some(query) = lower.split_once('?').map(|(_, query)| query) else {
        return false;
    };
    query.split('&').any(|parameter| {
        let key = parameter.split_once('=').map_or(parameter, |(key, _)| key);
        matches!(
            key,
            "x-amz-signature"
                | "x-amz-credential"
                | "x-goog-signature"
                | "signature"
                | "sig"
                | "token"
                | "access_token"
                | "credential"
        )
    })
}

fn valid_access_status(status: &str) -> bool {
    matches!(
        status,
        "UNKNOWN"
            | "NONE"
            | "AVAILABLE"
            | "TEMPORARILY_UNAVAILABLE"
            | "ACCESS_DENIED"
            | "NOT_FOUND"
            | "UNVERIFIED"
    )
}

fn valid_storage_reference(input: &StorageReferenceInput) -> bool {
    one_line(&input.storage_type, 64)
        && one_line(&input.locator, 4096)
        && !contains_durable_credential(&input.locator)
        && valid_optional(input.provider.as_deref(), 256, true)
        && valid_optional(input.environment_label.as_deref(), 256, true)
        && valid_optional(input.resolver_profile.as_deref(), 256, true)
        && valid_optional(input.notes.as_deref(), 4096, false)
        && valid_access_status(&input.access_status)
        && valid_optional(input.access_note.as_deref(), 4096, false)
}

fn valid_text(value: &str, max: usize) -> bool {
    !value.trim().is_empty() && value.len() <= max && !value.contains('\0')
}

fn valid_representation(input: &RepresentationInput) -> bool {
    one_line(&input.representation_type, 128)
        && matches!(
            input.producer_type.as_str(),
            "USER" | "THIRD_PARTY_HUMAN" | "EXTERNAL_SYSTEM" | "UNKNOWN"
        )
        && valid_optional(input.producer_label.as_deref(), 512, true)
        && valid_optional(input.production_method.as_deref(), 1024, true)
        && one_line(&input.scope_locator, 2048)
        && valid_text(&input.content, 65536)
        && matches!(
            input.completeness_status.as_str(),
            "COMPLETE" | "PARTIAL" | "UNKNOWN"
        )
        && input
            .epistemic_qualification
            .as_deref()
            .is_none_or(|value| valid_text(value, 4096))
        && input
            .limitations
            .as_deref()
            .is_none_or(|value| valid_text(value, 4096))
        && input.source_attribution.as_ref().is_none_or(|roles| {
            [
                &roles.written_by,
                &roles.spoken_by,
                &roles.cited_sources,
                &roles.citation_aliases,
            ]
            .into_iter()
            .all(|entries| entries.len() <= 8 && entries.iter().all(|s| one_line(s, 256)))
        })
}

fn valid_relationship(input: &ArtifactRelationshipInput) -> bool {
    input.subject_artifact_id != input.object_artifact_id
        && one_line(&input.relationship_type, 128)
        && input
            .qualification
            .as_deref()
            .is_none_or(|value| valid_text(value, 4096))
}

/// Record an external artifact identity and attach it to a Situation atomically.
/// Returns true for an exact idempotent replay.
pub async fn record_for_situation(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    input: &ArtifactInput,
) -> Result<bool, ArtifactError> {
    if !valid_artifact(input) {
        return Err(ArtifactError::Invalid);
    }
    let mut tx = scoped(pool, workspace, false).await?;
    lock_situation(&mut tx, workspace, situation).await?;
    let inserted = sqlx::query(
        "INSERT INTO niccolo.artifacts
         (workspace_id,artifact_id,artifact_type,label,declared_mime_type,
          declared_byte_length,declared_sha256,recorded_by_principal_id)
         VALUES($1,$2,$3,$4,$5,$6,$7,$8)
         ON CONFLICT(workspace_id,artifact_id) DO NOTHING",
    )
    .bind(workspace)
    .bind(input.artifact_id)
    .bind(&input.artifact_type)
    .bind(&input.label)
    .bind(&input.declared_mime_type)
    .bind(input.declared_byte_length)
    .bind(&input.declared_sha256)
    .bind(input.recorded_by)
    .execute(&mut *tx)
    .await?
    .rows_affected()
        == 1;
    if !inserted {
        let stored: Option<StoredArtifact> = sqlx::query_as(
            "SELECT artifact_type,label,declared_mime_type,declared_byte_length,
                        declared_sha256,recorded_by_principal_id
                 FROM niccolo.artifacts WHERE workspace_id=$1 AND artifact_id=$2",
        )
        .bind(workspace)
        .bind(input.artifact_id)
        .fetch_optional(&mut *tx)
        .await?;
        let expected = (
            input.artifact_type.clone(),
            input.label.clone(),
            input.declared_mime_type.clone(),
            input.declared_byte_length,
            input.declared_sha256.clone(),
            input.recorded_by,
        );
        if stored != Some(expected) {
            return Err(ArtifactError::Conflict);
        }
    }
    let attached = sqlx::query(
        "INSERT INTO niccolo.situation_artifacts
         (workspace_id,situation_id,artifact_id,added_by_principal_id)
         VALUES($1,$2,$3,$4) ON CONFLICT DO NOTHING",
    )
    .bind(workspace)
    .bind(situation)
    .bind(input.artifact_id)
    .bind(input.recorded_by)
    .execute(&mut *tx)
    .await?
    .rows_affected()
        == 1;
    if !attached {
        let actor: Option<Uuid> = sqlx::query_scalar(
            "SELECT added_by_principal_id FROM niccolo.situation_artifacts
             WHERE workspace_id=$1 AND situation_id=$2 AND artifact_id=$3",
        )
        .bind(workspace)
        .bind(situation)
        .bind(input.artifact_id)
        .fetch_optional(&mut *tx)
        .await?;
        if actor != Some(input.recorded_by) {
            return Err(ArtifactError::Conflict);
        }
    }
    if inserted || attached {
        checkpoint(
            &mut tx,
            workspace,
            situation,
            input.recorded_by,
            "ARTIFACT_ADDED",
        )
        .await?;
    }
    tx.commit().await?;
    Ok(!inserted && !attached)
}

pub async fn list_for_situation(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
) -> Result<Vec<ArtifactView>, ArtifactError> {
    let mut tx = scoped(pool, workspace, true).await?;
    let artifacts = list_for_situation_in(&mut tx, workspace, situation).await?;
    tx.commit().await?;
    Ok(artifacts)
}

async fn list_for_situation_in(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
) -> Result<Vec<ArtifactView>, ArtifactError> {
    let rows: Vec<ArtifactRow> = sqlx::query_as(
        "SELECT a.artifact_id,a.artifact_type,a.label,a.declared_mime_type,
                a.declared_byte_length,a.declared_sha256,a.recorded_by_principal_id,
                a.recorded_at::text
         FROM niccolo.situation_artifacts sa
         JOIN niccolo.artifacts a USING(workspace_id,artifact_id)
         WHERE sa.workspace_id=$1 AND sa.situation_id=$2
         ORDER BY sa.added_at,a.artifact_id LIMIT 1001",
    )
    .bind(workspace)
    .bind(situation)
    .fetch_all(&mut **tx)
    .await?;
    if rows.len() > 1000 {
        return Err(ArtifactError::Limit);
    }
    Ok(rows
        .into_iter()
        .map(
            |(
                artifact_id,
                artifact_type,
                label,
                declared_mime_type,
                declared_byte_length,
                declared_sha256,
                recorded_by,
                recorded_at,
            )| ArtifactView {
                artifact_id,
                artifact_type,
                label,
                declared_mime_type,
                declared_byte_length,
                declared_sha256,
                recorded_by,
                recorded_at,
                source_bytes_stored: false,
                artifact_was_inspected: false,
            },
        )
        .collect())
}

const STORAGE_REFERENCE_SELECT: &str =
    "SELECT r.artifact_id,r.storage_reference_id,r.storage_type,r.locator,r.provider,
                r.environment_label,r.resolver_profile,r.notes,
                COALESCE(access.access_status,'UNKNOWN'),
                COALESCE(access.status_basis,'HUMAN_DECLARATION'),access.note,
                r.recorded_by_principal_id,r.recorded_at::text
         FROM niccolo.situation_artifacts sa
         JOIN niccolo.artifact_storage_references r USING(workspace_id,artifact_id)
         LEFT JOIN LATERAL (
           SELECT e.access_status,e.status_basis,e.note
           FROM niccolo.artifact_storage_access_events e
           WHERE e.workspace_id=r.workspace_id AND e.artifact_id=r.artifact_id
             AND e.storage_reference_id=r.storage_reference_id
           ORDER BY e.event_no DESC LIMIT 1
         ) access ON true
         WHERE sa.workspace_id=$1 AND sa.situation_id=$2";

pub async fn situation_view(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
) -> Result<SituationArtifactView, ArtifactError> {
    let mut tx = scoped(pool, workspace, true).await?;
    let artifacts = list_for_situation_in(&mut tx, workspace, situation).await?;
    let storage_rows: Vec<StorageReferenceRow> = sqlx::query_as(&format!(
        "{STORAGE_REFERENCE_SELECT}
         ORDER BY r.recorded_at,r.storage_reference_id LIMIT 1001"
    ))
    .bind(workspace)
    .bind(situation)
    .fetch_all(&mut *tx)
    .await?;
    let representation_rows: Vec<RepresentationRow> = sqlx::query_as(
        "SELECT artifact_id,representation_id,representation_type,producer_type,
                producer_label,production_method,scope_locator,content,completeness_status,
                epistemic_qualification,limitations,source_attribution,recorded_by_principal_id,recorded_at::text
         FROM niccolo.situation_artifact_representations
         WHERE workspace_id=$1 AND situation_id=$2
         ORDER BY recorded_at,representation_id LIMIT 1001",
    )
    .bind(workspace)
    .bind(situation)
    .fetch_all(&mut *tx)
    .await?;
    let relationship_rows: Vec<RelationshipRow> = sqlx::query_as(
        "SELECT relationship_id,subject_artifact_id,object_artifact_id,
                subject_representation_id,object_representation_id,relationship_type,
                qualification,recorded_by_principal_id,recorded_at::text
         FROM niccolo.situation_artifact_relationships r
         WHERE workspace_id=$1 AND situation_id=$2
           AND NOT EXISTS (
             SELECT 1 FROM niccolo.artifact_relationship_withdrawals w
             WHERE (w.workspace_id,w.situation_id,w.relationship_id)=(r.workspace_id,r.situation_id,r.relationship_id)
           )
         ORDER BY recorded_at,relationship_id LIMIT 1001",
    )
    .bind(workspace)
    .bind(situation)
    .fetch_all(&mut *tx)
    .await?;
    if storage_rows.len() > 1000
        || representation_rows.len() > 1000
        || relationship_rows.len() > 1000
    {
        return Err(ArtifactError::Limit);
    }
    tx.commit().await?;
    Ok(SituationArtifactView {
        artifacts,
        storage_references: storage_rows
            .into_iter()
            .map(StorageReferenceView::from)
            .collect(),
        representations: representation_rows
            .into_iter()
            .map(RepresentationView::from)
            .collect(),
        relationships: relationship_rows
            .into_iter()
            .map(ArtifactRelationshipView::from)
            .collect(),
        parser_free_mvp: true,
        source_bytes_accepted: false,
        locators_dereferenced: false,
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StorageReferenceQuery {
    access_status: Option<String>,
    storage_type: Option<String>,
    provider: Option<String>,
    after: Option<Uuid>,
    limit: Option<u16>,
}

#[derive(Serialize)]
pub struct StorageReferencePage {
    records: Vec<StorageReferenceView>,
    next_after: Option<Uuid>,
}

pub async fn list_storage_references(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    artifact: Uuid,
    query: StorageReferenceQuery,
) -> Result<StorageReferencePage, ArtifactError> {
    let limit = query.limit.unwrap_or(25);
    if !(1..=100).contains(&limit)
        || query
            .access_status
            .as_deref()
            .is_some_and(|status| !valid_access_status(status))
        || query
            .storage_type
            .as_deref()
            .is_some_and(|kind| !one_line(kind, 64))
        || query
            .provider
            .as_deref()
            .is_some_and(|provider| !one_line(provider, 256))
    {
        return Err(ArtifactError::Invalid);
    }
    let mut tx = scoped(pool, workspace, true).await?;
    let attached: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM niccolo.situation_artifacts
         WHERE (workspace_id,situation_id,artifact_id)=($1,$2,$3))",
    )
    .bind(workspace)
    .bind(situation)
    .bind(artifact)
    .fetch_one(&mut *tx)
    .await?;
    if !attached {
        return Err(ArtifactError::Invisible);
    }
    let rows: Vec<StorageReferenceRow> = sqlx::query_as(&format!(
        "{STORAGE_REFERENCE_SELECT} AND r.artifact_id=$3
         AND ($4::uuid IS NULL OR r.storage_reference_id>$4)
         AND ($6::text IS NULL OR COALESCE(access.access_status,'UNKNOWN')=$6)
         AND ($7::text IS NULL OR r.storage_type=$7)
         AND ($8::text IS NULL OR r.provider=$8)
         ORDER BY r.storage_reference_id LIMIT $5"
    ))
    .bind(workspace)
    .bind(situation)
    .bind(artifact)
    .bind(query.after)
    .bind(i64::from(limit) + 1)
    .bind(query.access_status)
    .bind(query.storage_type)
    .bind(query.provider)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    let mut records: Vec<_> = rows.into_iter().map(StorageReferenceView::from).collect();
    let next_after = if records.len() > usize::from(limit) {
        records.pop();
        records.last().map(|entry| entry.storage_reference_id)
    } else {
        None
    };
    Ok(StorageReferencePage {
        records,
        next_after,
    })
}

pub async fn get_storage_reference(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    artifact: Uuid,
    reference: Uuid,
) -> Result<StorageReferenceView, ArtifactError> {
    let mut tx = scoped(pool, workspace, true).await?;
    let row: StorageReferenceRow = sqlx::query_as(&format!(
        "{STORAGE_REFERENCE_SELECT} AND (r.artifact_id,r.storage_reference_id)=($3,$4)"
    ))
    .bind(workspace)
    .bind(situation)
    .bind(artifact)
    .bind(reference)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(ArtifactError::Invisible)?;
    tx.commit().await?;
    Ok(row.into())
}

/// Add a location declaration and its initial human-declared access state.
/// Locators are persisted as protected metadata and are never dereferenced.
/// Returns true for an exact idempotent replay.
pub async fn record_storage_reference(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    artifact: Uuid,
    input: &StorageReferenceInput,
) -> Result<bool, ArtifactError> {
    if !valid_storage_reference(input) {
        return Err(ArtifactError::Invalid);
    }
    let mut tx = scoped(pool, workspace, false).await?;
    lock_situation(&mut tx, workspace, situation).await?;
    let attached: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM niccolo.situation_artifacts
         WHERE workspace_id=$1 AND situation_id=$2 AND artifact_id=$3)",
    )
    .bind(workspace)
    .bind(situation)
    .bind(artifact)
    .fetch_one(&mut *tx)
    .await?;
    if !attached {
        return Err(ArtifactError::Invisible);
    }
    let inserted = sqlx::query(
        "INSERT INTO niccolo.artifact_storage_references
         (workspace_id,artifact_id,storage_reference_id,storage_type,locator,
          provider,environment_label,resolver_profile,notes,recorded_by_principal_id)
         VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)
         ON CONFLICT(workspace_id,artifact_id,storage_reference_id) DO NOTHING",
    )
    .bind(workspace)
    .bind(artifact)
    .bind(input.storage_reference_id)
    .bind(&input.storage_type)
    .bind(&input.locator)
    .bind(&input.provider)
    .bind(&input.environment_label)
    .bind(&input.resolver_profile)
    .bind(&input.notes)
    .bind(input.recorded_by)
    .execute(&mut *tx)
    .await?
    .rows_affected()
        == 1;
    if !inserted {
        let stored: Option<StoredReference> = sqlx::query_as(
            "SELECT storage_type,locator,provider,environment_label,resolver_profile,notes,
                    recorded_by_principal_id
             FROM niccolo.artifact_storage_references
             WHERE workspace_id=$1 AND artifact_id=$2 AND storage_reference_id=$3",
        )
        .bind(workspace)
        .bind(artifact)
        .bind(input.storage_reference_id)
        .fetch_optional(&mut *tx)
        .await?;
        if stored
            != Some((
                input.storage_type.clone(),
                input.locator.clone(),
                input.provider.clone(),
                input.environment_label.clone(),
                input.resolver_profile.clone(),
                input.notes.clone(),
                input.recorded_by,
            ))
        {
            return Err(ArtifactError::Conflict);
        }
    }
    let event_inserted = record_storage_access_event_in(
        &mut tx,
        workspace,
        artifact,
        input.storage_reference_id,
        &AccessEventInput {
            id: input.access_event_id,
            status: &input.access_status,
            note: input.access_note.as_deref(),
            recorded_by: input.recorded_by,
        },
    )
    .await?;
    if inserted || event_inserted {
        checkpoint(
            &mut tx,
            workspace,
            situation,
            input.recorded_by,
            "ARTIFACT_STORAGE_RECORDED",
        )
        .await?;
    }
    tx.commit().await?;
    Ok(!inserted && !event_inserted)
}

async fn record_storage_access_event_in(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    artifact: Uuid,
    reference: Uuid,
    input: &AccessEventInput<'_>,
) -> Result<bool, ArtifactError> {
    let inserted = sqlx::query(
        "INSERT INTO niccolo.artifact_storage_access_events
         (workspace_id,artifact_id,storage_reference_id,access_event_id,access_status,
          status_basis,note,recorded_by_principal_id)
         VALUES($1,$2,$3,$4,$5,'HUMAN_DECLARATION',$6,$7)
         ON CONFLICT(workspace_id,artifact_id,storage_reference_id,access_event_id) DO NOTHING",
    )
    .bind(workspace)
    .bind(artifact)
    .bind(reference)
    .bind(input.id)
    .bind(input.status)
    .bind(input.note)
    .bind(input.recorded_by)
    .execute(&mut **tx)
    .await?
    .rows_affected()
        == 1;
    if !inserted {
        let stored: Option<StoredAccessEvent> = sqlx::query_as(
            "SELECT access_status,status_basis,note,recorded_by_principal_id
             FROM niccolo.artifact_storage_access_events
             WHERE workspace_id=$1 AND artifact_id=$2 AND storage_reference_id=$3
               AND access_event_id=$4",
        )
        .bind(workspace)
        .bind(artifact)
        .bind(reference)
        .bind(input.id)
        .fetch_optional(&mut **tx)
        .await?;
        if stored
            != Some((
                input.status.to_owned(),
                "HUMAN_DECLARATION".into(),
                input.note.map(str::to_owned),
                input.recorded_by,
            ))
        {
            return Err(ArtifactError::Conflict);
        }
    }
    Ok(inserted)
}

pub async fn get_representation(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    artifact: Uuid,
    representation: Uuid,
) -> Result<RepresentationView, ArtifactError> {
    let mut tx = scoped(pool, workspace, true).await?;
    let row: RepresentationRow = sqlx::query_as(
        "SELECT artifact_id,representation_id,representation_type,producer_type,
                producer_label,production_method,scope_locator,content,completeness_status,
                epistemic_qualification,limitations,source_attribution,recorded_by_principal_id,recorded_at::text
         FROM niccolo.situation_artifact_representations
         WHERE (workspace_id,situation_id,artifact_id,representation_id)=($1,$2,$3,$4)",
    )
    .bind(workspace)
    .bind(situation)
    .bind(artifact)
    .bind(representation)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(ArtifactError::Invisible)?;
    tx.commit().await?;
    Ok(row.into())
}

/// Persist text explicitly supplied as an attributed representation of an
/// attached artifact. This operation does not derive the text from the artifact.
/// Returns true for an exact idempotent replay.
pub async fn record_representation(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    artifact: Uuid,
    input: &RepresentationInput,
) -> Result<bool, ArtifactError> {
    if !valid_representation(input) {
        return Err(ArtifactError::Invalid);
    }
    let mut tx = scoped(pool, workspace, false).await?;
    lock_situation(&mut tx, workspace, situation).await?;
    let inserted = sqlx::query(
        "INSERT INTO niccolo.situation_artifact_representations
         (workspace_id,situation_id,artifact_id,representation_id,representation_type,
          producer_type,producer_label,production_method,scope_locator,content,
          completeness_status,epistemic_qualification,limitations,source_attribution,recorded_by_principal_id)
         VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15)
         ON CONFLICT(workspace_id,situation_id,representation_id) DO NOTHING",
    )
    .bind(workspace)
    .bind(situation)
    .bind(artifact)
    .bind(input.representation_id)
    .bind(&input.representation_type)
    .bind(&input.producer_type)
    .bind(&input.producer_label)
    .bind(&input.production_method)
    .bind(&input.scope_locator)
    .bind(&input.content)
    .bind(&input.completeness_status)
    .bind(&input.epistemic_qualification)
    .bind(&input.limitations)
    .bind(input.source_attribution.as_ref().map(Json))
    .bind(input.recorded_by)
    .execute(&mut *tx)
    .await?
    .rows_affected()
        == 1;
    if !inserted {
        let stored: Option<StoredRepresentation> = sqlx::query_as(
            "SELECT artifact_id,representation_type,producer_type,producer_label,
                    production_method,scope_locator,content,completeness_status,
                    epistemic_qualification,limitations,source_attribution,recorded_by_principal_id
             FROM niccolo.situation_artifact_representations
             WHERE workspace_id=$1 AND situation_id=$2 AND representation_id=$3",
        )
        .bind(workspace)
        .bind(situation)
        .bind(input.representation_id)
        .fetch_optional(&mut *tx)
        .await?;
        if stored
            != Some((
                artifact,
                input.representation_type.clone(),
                input.producer_type.clone(),
                input.producer_label.clone(),
                input.production_method.clone(),
                input.scope_locator.clone(),
                input.content.clone(),
                input.completeness_status.clone(),
                input.epistemic_qualification.clone(),
                input.limitations.clone(),
                input.source_attribution.clone().map(Json),
                input.recorded_by,
            ))
        {
            return Err(ArtifactError::Conflict);
        }
    }
    if inserted {
        checkpoint(
            &mut tx,
            workspace,
            situation,
            input.recorded_by,
            "ARTIFACT_REPRESENTATION_ADDED",
        )
        .await?;
    }
    tx.commit().await?;
    Ok(!inserted)
}

/// Record a qualified relationship asserted between two artifacts already
/// attached to the same Situation. Returns true for an exact replay.
pub async fn record_relationship(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    input: &ArtifactRelationshipInput,
) -> Result<bool, ArtifactError> {
    record_scoped_relationship(
        pool,
        workspace,
        situation,
        input,
        ArtifactRelationshipScope::default(),
    )
    .await
}

/// An endpoint without a representation ID refers to its entire artifact.
pub async fn record_scoped_relationship(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    input: &ArtifactRelationshipInput,
    scope: ArtifactRelationshipScope,
) -> Result<bool, ArtifactError> {
    record_dated_relationship(pool, workspace, situation, input, scope, None).await
}

pub(crate) async fn record_dated_relationship(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    input: &ArtifactRelationshipInput,
    scope: ArtifactRelationshipScope,
    available_on: Option<&str>,
) -> Result<bool, ArtifactError> {
    let mut tx = scoped(pool, workspace, false).await?;
    let inserted =
        record_scoped_relationship_in(&mut tx, workspace, situation, input, scope, available_on)
            .await?;
    if inserted {
        checkpoint(
            &mut tx,
            workspace,
            situation,
            input.recorded_by,
            "ARTIFACT_RELATIONSHIP_ADDED",
        )
        .await?;
    }
    tx.commit().await?;
    Ok(!inserted)
}

async fn record_scoped_relationship_in(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    input: &ArtifactRelationshipInput,
    scope: ArtifactRelationshipScope,
    available_on: Option<&str>,
) -> Result<bool, ArtifactError> {
    if !valid_relationship(input)
        || available_on
            .is_some_and(|day| !crate::epistemic_workbench::public_prominence::calendar_date(day))
    {
        return Err(ArtifactError::Invalid);
    }
    let endpoints: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM niccolo.situation_artifacts
         WHERE workspace_id=$1 AND situation_id=$2 AND artifact_id IN ($3,$4)",
    )
    .bind(workspace)
    .bind(situation)
    .bind(input.subject_artifact_id)
    .bind(input.object_artifact_id)
    .fetch_one(&mut **tx)
    .await?;
    if endpoints != 2 {
        return Err(ArtifactError::Invisible);
    }
    let inserted = sqlx::query(
        "INSERT INTO niccolo.situation_artifact_relationships
         (workspace_id,situation_id,relationship_id,subject_artifact_id,
          object_artifact_id,subject_representation_id,object_representation_id,
          relationship_type,qualification,recorded_by_principal_id,available_on)
         VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11::text::date)
         ON CONFLICT(workspace_id,situation_id,relationship_id) DO NOTHING",
    )
    .bind(workspace)
    .bind(situation)
    .bind(input.relationship_id)
    .bind(input.subject_artifact_id)
    .bind(input.object_artifact_id)
    .bind(scope.subject_representation_id)
    .bind(scope.object_representation_id)
    .bind(&input.relationship_type)
    .bind(&input.qualification)
    .bind(input.recorded_by)
    .bind(available_on)
    .execute(&mut **tx)
    .await
    .map_err(|error| match &error {
        sqlx::Error::Database(database)
            if matches!(
                database.constraint(),
                Some(
                    "artifact_relationship_subject_representation"
                        | "artifact_relationship_object_representation"
                )
            ) =>
        {
            ArtifactError::Invalid
        }
        _ => ArtifactError::Database(error),
    })?
    .rows_affected()
        == 1;
    if !inserted {
        let stored: Option<StoredRelationship> = sqlx::query_as(
            "SELECT subject_artifact_id,object_artifact_id,
                    subject_representation_id,object_representation_id,relationship_type,
                    qualification,recorded_by_principal_id,to_char(available_on,'YYYY-MM-DD')
             FROM niccolo.situation_artifact_relationships
             WHERE workspace_id=$1 AND situation_id=$2 AND relationship_id=$3",
        )
        .bind(workspace)
        .bind(situation)
        .bind(input.relationship_id)
        .fetch_optional(&mut **tx)
        .await?;
        if stored
            != Some((
                input.subject_artifact_id,
                input.object_artifact_id,
                scope.subject_representation_id,
                scope.object_representation_id,
                input.relationship_type.clone(),
                input.qualification.clone(),
                input.recorded_by,
                available_on.map(str::to_owned),
            ))
        {
            return Err(ArtifactError::Conflict);
        }
    }
    Ok(inserted)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> ArtifactInput {
        ArtifactInput {
            artifact_id: Uuid::nil(),
            artifact_type: "VIDEO".into(),
            label: "meeting.mp4".into(),
            declared_mime_type: Some("video/mp4".into()),
            declared_byte_length: Some(18_000_000_000),
            declared_sha256: Some("a".repeat(64)),
            recorded_by: Uuid::nil(),
        }
    }

    #[test]
    fn artifact_metadata_is_bounded_but_not_bounded_by_file_size() {
        assert!(valid_artifact(&sample()));
        let mut invalid = sample();
        invalid.label = "bad\nlabel".into();
        assert!(!valid_artifact(&invalid));
        invalid = sample();
        invalid.declared_sha256 = Some("A".repeat(64));
        assert!(!valid_artifact(&invalid));
    }

    #[test]
    fn durable_credentials_are_not_artifact_metadata() {
        let base = StorageReferenceInput {
            storage_reference_id: Uuid::nil(),
            access_event_id: Uuid::nil(),
            storage_type: "S3".into(),
            locator: "s3://client/case/video.mp4".into(),
            provider: Some("AWS".into()),
            environment_label: Some("client legal".into()),
            resolver_profile: Some("client-legal-s3-readonly".into()),
            notes: None,
            access_status: "NONE".into(),
            access_note: Some("Niccolò has no credentials".into()),
            recorded_by: Uuid::nil(),
        };
        assert!(valid_storage_reference(&base));
        let mut signed = base.clone();
        signed.locator = "https://example.invalid/x?X-Amz-Signature=secret".into();
        assert!(!valid_storage_reference(&signed));
    }

    #[test]
    fn human_representation_preserves_multiline_text_and_attribution() {
        let input = RepresentationInput {
            representation_id: Uuid::nil(),
            representation_type: "HUMAN_TRANSCRIPTION".into(),
            producer_type: "USER".into(),
            producer_label: Some("Renato".into()),
            production_method: Some("typed while viewing the external artifact".into()),
            scope_locator: "pages 7-9".into(),
            content: "First line\nSecond line".into(),
            completeness_status: "PARTIAL".into(),
            epistemic_qualification: Some("not independently verified".into()),
            source_attribution: None,
            limitations: Some("figures omitted".into()),
            recorded_by: Uuid::nil(),
        };
        assert!(valid_representation(&input));
        let mut invalid = input.clone();
        invalid.scope_locator = "page 7\npage 8".into();
        assert!(!valid_representation(&invalid));
    }
}
