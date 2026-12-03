//! v0.276-v0.290: model-adapter boundary plus durable invocation ledger.
//! Adapter output is data to inspect; successful transport does not establish truth.
use crate::bff_operations::OperationScope;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Postgres, Transaction};
use std::{
    future::Future,
    io::{Read, Write},
    net::{TcpStream, ToSocketAddrs},
    pin::Pin,
    sync::Arc,
    time::{Duration, Instant},
};
use uuid::Uuid;

#[derive(Debug, thiserror::Error)]
pub enum ModelError {
    #[error("database unavailable: {0}")]
    Database(#[from] sqlx::Error),
    #[error("serialization failed: {0}")]
    Serialization(#[from] serde_json::Error),
    #[error("invalid model request")]
    Invalid,
    #[error("model invocation failed: {0}")]
    Provider(String),
    #[error("model invocation failed: HTTP {0}")]
    HttpStatus(u16),
    #[error("invalid model response: {reason}")]
    InvalidResponse {
        reason: &'static str,
        prompt_tokens: Option<i64>,
        completion_tokens: Option<i64>,
    },
    #[error("provider response too large")]
    ResponseTooLarge,
    #[error("model invocation timed out")]
    Timeout,
    #[error("operation deadline exceeded")]
    Deadline,
    #[error("model invocation is no longer active")]
    InvocationNoLongerActive,
    #[error("model invocation token budget exceeded")]
    Budget,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelRequest {
    pub purpose: String,
    pub input: Value,
    pub output_contract: Value,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelResponse {
    pub value: Value,
    pub prompt_tokens: Option<i64>,
    pub completion_tokens: Option<i64>,
    #[serde(default)]
    pub effective_provider: Option<String>,
    #[serde(default)]
    pub effective_model: Option<String>,
    #[serde(default)]
    pub fallback_used: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InvocationPolicy {
    pub timeout_ms: u64,
    pub max_attempts: u32,
    pub max_total_tokens: Option<i64>,
}
impl Default for InvocationPolicy {
    fn default() -> Self {
        Self {
            timeout_ms: 30_000,
            max_attempts: 1,
            max_total_tokens: None,
        }
    }
}
impl InvocationPolicy {
    pub fn validate(self) -> Result<Self, ModelError> {
        if !(1..=120_000).contains(&self.timeout_ms)
            || !(1..=8).contains(&self.max_attempts)
            || self.max_total_tokens.is_some_and(|v| v < 0)
        {
            return Err(ModelError::Invalid);
        }
        Ok(self)
    }
}

pub type ModelFuture<'a> =
    Pin<Box<dyn Future<Output = Result<ModelResponse, ModelError>> + Send + 'a>>;
pub trait ReasoningModel: Send + Sync {
    fn provider(&self) -> &str;
    fn model(&self) -> &str;
    fn invocation_timeout_ms(&self) -> u64 {
        InvocationPolicy::default().timeout_ms
    }
    fn invoke<'a>(&'a self, request: &'a ModelRequest) -> ModelFuture<'a>;
}

fn valid_model_identity(identity: &str) -> bool {
    !identity.trim().is_empty() && !identity.contains('\0')
}

#[derive(Clone, Debug)]
pub struct DeterministicModel {
    provider: String,
    model: String,
}
impl DeterministicModel {
    pub fn new(provider: &str, model: &str) -> Result<Self, ModelError> {
        if !valid_model_identity(provider) || !valid_model_identity(model) {
            return Err(ModelError::Invalid);
        }
        Ok(Self {
            provider: provider.into(),
            model: model.into(),
        })
    }
}
impl ReasoningModel for DeterministicModel {
    fn provider(&self) -> &str {
        &self.provider
    }
    fn model(&self) -> &str {
        &self.model
    }
    fn invoke<'a>(&'a self, request: &'a ModelRequest) -> ModelFuture<'a> {
        Box::pin(async move {
            let value = if request.purpose == "SYNTHESIZE" {
                serde_json::json!({
                    "purpose": request.purpose, "status": "deterministic-test-adapter",
                    "niccolo_artifact": {"answer_text":"Deterministic provisional synthesis.","coverage_note":"Synthetic adapter; no truth claim.","claims":[]}
                })
            } else if matches!(
                request.purpose.as_str(),
                "ASSESS_CONTEXT"
                    | "CHECK_ASSUMPTIONS"
                    | "PROPOSE_CLARIFICATION"
                    | "CHECK_ALTERNATIVES"
            ) {
                serde_json::json!({"purpose":request.purpose,"status":"deterministic-test-adapter","niccolo_update":{"assumptions":[],"evidence_gaps":[],"clarifications":[]}})
            } else if request.purpose == "CHALLENGE_SYNTHESIS" {
                serde_json::json!({"purpose":request.purpose,"status":"deterministic-test-adapter","niccolo_challenge":{"challenges":[]}})
            } else {
                serde_json::json!({
                    "purpose": request.purpose, "status": "deterministic-test-adapter",
                    "input": request.input, "contract": request.output_contract
                })
            };
            Ok(ModelResponse {
                value,
                prompt_tokens: Some(0),
                completion_tokens: Some(0),
                effective_provider: None,
                effective_model: None,
                fallback_used: false,
            })
        })
    }
}

pub struct FailoverModel {
    primary: std::sync::Arc<dyn ReasoningModel>,
    fallback: std::sync::Arc<dyn ReasoningModel>,
}
impl FailoverModel {
    pub fn new(
        primary: std::sync::Arc<dyn ReasoningModel>,
        fallback: std::sync::Arc<dyn ReasoningModel>,
    ) -> Self {
        Self { primary, fallback }
    }
}
impl ReasoningModel for FailoverModel {
    fn provider(&self) -> &str {
        "niccolo-router"
    }
    fn model(&self) -> &str {
        "explicit-failover-v1"
    }
    fn invoke<'a>(&'a self, request: &'a ModelRequest) -> ModelFuture<'a> {
        Box::pin(async move {
            match self.primary.invoke(request).await {
                Ok(mut r) => {
                    r.effective_provider
                        .get_or_insert_with(|| self.primary.provider().into());
                    r.effective_model
                        .get_or_insert_with(|| self.primary.model().into());
                    Ok(r)
                }
                Err(error) if retryable_model_error(&error) => {
                    let mut r = self.fallback.invoke(request).await?;
                    r.effective_provider
                        .get_or_insert_with(|| self.fallback.provider().into());
                    r.effective_model
                        .get_or_insert_with(|| self.fallback.model().into());
                    r.fallback_used = true;
                    Ok(r)
                }
                Err(error) => Err(error),
            }
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InvocationScope {
    pub operation: OperationScope,
    pub plan_revision: i64,
    pub step_id: Uuid,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InvocationView {
    pub invocation_id: Uuid,
    pub provider: String,
    pub model: String,
    pub status: String,
    pub request_sha256: String,
    pub response_sha256: Option<String>,
    pub response: Option<Value>,
    pub effective_provider: Option<String>,
    pub effective_model: Option<String>,
    pub fallback_used: bool,
}

fn digest(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}
async fn scoped(
    pool: &PgPool,
    workspace: Uuid,
    read_only: bool,
) -> Result<Transaction<'_, Postgres>, ModelError> {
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
        return Err(ModelError::Invalid);
    }
    let _: String = sqlx::query_scalar("SELECT set_config('niccolo.workspace_id',$1,true)")
        .bind(workspace.to_string())
        .fetch_one(&mut *tx)
        .await?;
    crate::authz::bind_auth_digest(&mut tx).await?;
    Ok(tx)
}

pub async fn invoke_recorded<M: ReasoningModel + ?Sized>(
    pool: &PgPool,
    scope: InvocationScope,
    actor: Uuid,
    model: &M,
    request: &ModelRequest,
) -> Result<InvocationView, ModelError> {
    invoke_recorded_with_policy(
        pool,
        scope,
        actor,
        model,
        request,
        InvocationPolicy::default(),
    )
    .await
}

fn retryable_model_error(error: &ModelError) -> bool {
    matches!(
        error,
        ModelError::Provider(_)
            | ModelError::Timeout
            | ModelError::HttpStatus(408 | 429 | 500..=599)
    )
}

pub async fn invoke_recorded_with_policy<M: ReasoningModel + ?Sized>(
    pool: &PgPool,
    scope: InvocationScope,
    actor: Uuid,
    model: &M,
    request: &ModelRequest,
    policy: InvocationPolicy,
) -> Result<InvocationView, ModelError> {
    let policy = policy.validate()?;
    if request.purpose.trim().is_empty()
        || !valid_model_identity(model.provider())
        || !valid_model_identity(model.model())
    {
        return Err(ModelError::Invalid);
    }
    let request_json = serde_json::to_string(request)?;
    if request_json.len() > 1_048_576 {
        return Err(ModelError::Invalid);
    }
    let request_sha = digest(&request_json);
    let invocation = Uuid::new_v4();
    let mut tx = scoped(pool, scope.operation.workspace, false).await?;
    let operation_state: Option<String> = sqlx::query_scalar(
        "SELECT state FROM niccolo.bff_operations
         WHERE workspace_id=$1 AND situation_id=$2 AND operation_id=$3
         FOR SHARE",
    )
    .bind(scope.operation.workspace)
    .bind(scope.operation.situation)
    .bind(scope.operation.operation)
    .fetch_optional(&mut *tx)
    .await?;
    if operation_state
        .as_deref()
        .is_none_or(|state| matches!(state, "SUCCEEDED" | "FAILED" | "CANCELLED"))
    {
        return Err(ModelError::InvocationNoLongerActive);
    }
    // Read the current revision after taking the operation lock because
    // replanning can commit a new revision without modifying that row.
    let admitted_at = Instant::now();
    let (current_revision, remaining_ms): (Option<i64>, Option<i64>) = sqlx::query_as(
        "SELECT (
             SELECT p.plan_revision FROM niccolo.agentic_plans p
             WHERE p.workspace_id=o.workspace_id AND p.situation_id=o.situation_id
               AND p.operation_id=o.operation_id
             ORDER BY p.plan_revision DESC LIMIT 1
         ), CASE
                WHEN o.deadline_at IS NULL OR o.deadline_at = 'infinity'::timestamptz THEN NULL
                WHEN o.deadline_at = '-infinity'::timestamptz THEN 0
                ELSE GREATEST(0, FLOOR(EXTRACT(EPOCH FROM (o.deadline_at - clock_timestamp()))*1000)::bigint)
            END
         FROM niccolo.bff_operations o
         WHERE o.workspace_id=$1 AND o.situation_id=$2 AND o.operation_id=$3",
    )
    .bind(scope.operation.workspace)
    .bind(scope.operation.situation)
    .bind(scope.operation.operation)
    .fetch_one(&mut *tx)
    .await?;
    if current_revision != Some(scope.plan_revision) {
        return Err(ModelError::InvocationNoLongerActive);
    }
    if remaining_ms == Some(0) {
        return Err(ModelError::Deadline);
    }
    sqlx::query("INSERT INTO niccolo.model_invocations(workspace_id,situation_id,operation_id,plan_revision,step_id,invocation_id,provider,model,request_json,request_sha256,status,recorded_by_principal_id,timeout_ms,max_total_tokens) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,'STARTED',$11,$12,$13)")
      .bind(scope.operation.workspace).bind(scope.operation.situation).bind(scope.operation.operation).bind(scope.plan_revision).bind(scope.step_id).bind(invocation).bind(model.provider()).bind(model.model()).bind(&request_json).bind(&request_sha).bind(actor).bind(policy.timeout_ms as i32).bind(policy.max_total_tokens).execute(&mut *tx).await?;
    tx.commit().await?;
    let started = Instant::now();
    let mut last_error = ModelError::Provider("no attempt made".into());
    let mut attempts_made = 0;
    let mut reported_usage = (None, None);
    let attempt_timeout = Duration::from_millis(policy.timeout_ms);
    let operation_time = remaining_ms.map(|ms| Duration::from_millis(ms as u64));
    for attempt in 1..=policy.max_attempts {
        let timeout = operation_time.map_or(attempt_timeout, |total| {
            attempt_timeout.min(total.saturating_sub(admitted_at.elapsed()))
        });
        if timeout.is_zero() {
            last_error = ModelError::Deadline;
            break;
        }
        attempts_made = attempt;
        let outcome = tokio::time::timeout(timeout, model.invoke(request)).await;
        match outcome {
            Ok(Ok(response)) => {
                let invalid_usage = response.prompt_tokens.is_some_and(|n| n < 0)
                    || response.completion_tokens.is_some_and(|n| n < 0);
                if !invalid_usage {
                    reported_usage = (response.prompt_tokens, response.completion_tokens);
                }
                let total = i128::from(response.prompt_tokens.unwrap_or(0))
                    + i128::from(response.completion_tokens.unwrap_or(0));
                // A broken provider response must reach the FAILED ledger transition;
                // returning early here would strand this invocation as STARTED.
                if invalid_usage
                    || [
                        response.effective_provider.as_deref(),
                        response.effective_model.as_deref(),
                    ]
                    .into_iter()
                    .flatten()
                    .any(|identity| !valid_model_identity(identity))
                {
                    last_error = ModelError::Invalid;
                } else if policy
                    .max_total_tokens
                    .is_some_and(|max| total > i128::from(max))
                {
                    last_error = ModelError::Budget;
                } else {
                    let response_json = serde_json::to_string(&response.value)?;
                    if response_json.len() > 1_048_576 {
                        last_error = ModelError::Invalid;
                        break;
                    }
                    let response_sha = digest(&response_json);
                    let effective_provider = response
                        .effective_provider
                        .unwrap_or_else(|| model.provider().into());
                    let effective_model = response
                        .effective_model
                        .unwrap_or_else(|| model.model().into());
                    let mut tx = scoped(pool, scope.operation.workspace, false).await?;
                    let changed = sqlx::query(
                        "UPDATE niccolo.model_invocations
                         SET response_json=$7, response_sha256=$8, status='SUCCEEDED',
                             prompt_tokens=$9, completion_tokens=$10, attempt_count=$11,
                             latency_ms=$12, effective_provider=$13, effective_model=$14,
                             fallback_used=$15, completed_at=clock_timestamp()
                         WHERE workspace_id=$1 AND situation_id=$2 AND operation_id=$3
                           AND plan_revision=$4 AND step_id=$5 AND invocation_id=$6
                           AND status='STARTED'",
                    )
                    .bind(scope.operation.workspace)
                    .bind(scope.operation.situation)
                    .bind(scope.operation.operation)
                    .bind(scope.plan_revision)
                    .bind(scope.step_id)
                    .bind(invocation)
                    .bind(&response_json)
                    .bind(&response_sha)
                    .bind(response.prompt_tokens)
                    .bind(response.completion_tokens)
                    .bind(attempt as i32)
                    .bind(started.elapsed().as_millis() as i64)
                    .bind(&effective_provider)
                    .bind(&effective_model)
                    .bind(response.fallback_used)
                    .execute(&mut *tx)
                    .await?
                    .rows_affected();
                    if changed != 1 {
                        return Err(ModelError::InvocationNoLongerActive);
                    }
                    tx.commit().await?;
                    return Ok(InvocationView {
                        invocation_id: invocation,
                        provider: model.provider().into(),
                        model: model.model().into(),
                        status: "SUCCEEDED".into(),
                        request_sha256: request_sha,
                        response_sha256: Some(response_sha),
                        response: Some(response.value),
                        effective_provider: Some(effective_provider),
                        effective_model: Some(effective_model),
                        fallback_used: response.fallback_used,
                    });
                }
            }
            Ok(Err(error)) => {
                if let ModelError::InvalidResponse {
                    prompt_tokens,
                    completion_tokens,
                    ..
                } = &error
                {
                    reported_usage = (
                        prompt_tokens.filter(|tokens| *tokens >= 0),
                        completion_tokens.filter(|tokens| *tokens >= 0),
                    );
                }
                last_error = error;
            }
            Err(_) => last_error = ModelError::Timeout,
        }
        // A known token-budget breach or malformed provider output must not
        // trigger another paid call. Retry only transient provider failures.
        if !retryable_model_error(&last_error) {
            break;
        }
        if attempt < policy.max_attempts {
            let mut tx = scoped(pool, scope.operation.workspace, true).await?;
            let state: Option<(String, bool)> = sqlx::query_as(
                "SELECT i.status, o.state IN ('SUCCEEDED','FAILED','CANCELLED')
                     OR coalesce(o.deadline_at <= clock_timestamp(), false)
                     OR i.plan_revision IS DISTINCT FROM (
                         SELECT p.plan_revision FROM niccolo.agentic_plans p
                         WHERE p.workspace_id=i.workspace_id AND p.situation_id=i.situation_id
                           AND p.operation_id=i.operation_id
                         ORDER BY p.plan_revision DESC LIMIT 1
                     )
                 FROM niccolo.model_invocations i
                 JOIN niccolo.bff_operations o USING (workspace_id,situation_id,operation_id)
                 WHERE i.workspace_id=$1 AND i.situation_id=$2 AND i.operation_id=$3
                   AND i.plan_revision=$4 AND i.step_id=$5 AND i.invocation_id=$6",
            )
            .bind(scope.operation.workspace)
            .bind(scope.operation.situation)
            .bind(scope.operation.operation)
            .bind(scope.plan_revision)
            .bind(scope.step_id)
            .bind(invocation)
            .fetch_optional(&mut *tx)
            .await?;
            tx.commit().await?;
            match state
                .as_ref()
                .map(|(status, blocked)| (status.as_str(), *blocked))
            {
                Some(("STARTED", true)) => break,
                Some(("STARTED", false)) => {}
                _ => return Err(ModelError::InvocationNoLongerActive),
            }
        }
    }
    let budget = matches!(last_error, ModelError::Budget);
    let message = last_error.to_string();
    let message = crate::bff_operations::persistable_failure_detail(&message);
    let mut tx = scoped(pool, scope.operation.workspace, false).await?;
    let changed = sqlx::query("UPDATE niccolo.model_invocations SET status='FAILED',error_code=$7,error_message=$8,attempt_count=$9,latency_ms=$10,budget_exceeded=$11,prompt_tokens=$12,completion_tokens=$13,completed_at=clock_timestamp() WHERE workspace_id=$1 AND situation_id=$2 AND operation_id=$3 AND plan_revision=$4 AND step_id=$5 AND invocation_id=$6 AND status='STARTED'")
      .bind(scope.operation.workspace).bind(scope.operation.situation).bind(scope.operation.operation).bind(scope.plan_revision).bind(scope.step_id).bind(invocation).bind(if budget{"BUDGET_EXCEEDED"}else if matches!(last_error,ModelError::Timeout | ModelError::Deadline){"TIMEOUT"}else{"PROVIDER_ERROR"}).bind(message).bind(attempts_made as i32).bind(started.elapsed().as_millis() as i64).bind(budget).bind(reported_usage.0).bind(reported_usage.1).execute(&mut *tx).await?.rows_affected();
    if changed != 1 {
        return Err(ModelError::InvocationNoLongerActive);
    }
    tx.commit().await?;
    Err(last_error)
}

#[derive(Clone, Debug)]
struct ParsedEndpoint {
    scheme: String,
    host: String,
    port: u16,
    path: String,
}
impl ParsedEndpoint {
    fn parse(raw: &str) -> Result<Self, ModelError> {
        let (scheme, rest) = raw.split_once("://").ok_or(ModelError::Invalid)?;
        if !matches!(scheme, "http" | "https") || rest.is_empty() {
            return Err(ModelError::Invalid);
        }
        let (authority, path) = match rest.split_once('/') {
            Some((a, p)) => (a, format!("/{p}")),
            None => (rest, "/".to_string()),
        };
        // The authority will be sent as Host and used for DNS/TLS. Reject
        // ambiguous or header-unsafe forms before constructing HTTP bytes.
        if authority.is_empty()
            || authority.contains('@')
            || authority
                .bytes()
                .any(|b| b.is_ascii_control() || b.is_ascii_whitespace())
            || authority.contains(['?', '#', '\\'])
        {
            return Err(ModelError::Invalid);
        }
        let (host, port) = if let Some((h, p)) = authority.rsplit_once(':') {
            if h.contains(':') {
                return Err(ModelError::Invalid);
            }
            (
                h.to_string(),
                p.parse::<u16>().map_err(|_| ModelError::Invalid)?,
            )
        } else {
            (
                authority.to_string(),
                if scheme == "https" { 443 } else { 80 },
            )
        };
        if host.trim().is_empty()
            || port == 0
            || path
                .bytes()
                .any(|b| b.is_ascii_control() || b.is_ascii_whitespace())
            || path.contains(['#', '\\'])
        {
            return Err(ModelError::Invalid);
        }
        if scheme == "http" && !matches!(host.as_str(), "127.0.0.1" | "localhost") {
            return Err(ModelError::Invalid);
        }
        Ok(Self {
            scheme: scheme.into(),
            host,
            port,
            path,
        })
    }

    fn host_header(&self) -> String {
        let default = (self.scheme == "https" && self.port == 443)
            || (self.scheme == "http" && self.port == 80);
        if default {
            self.host.clone()
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }
}

struct DeadlineSocket {
    socket: TcpStream,
    deadline: Instant,
}

fn time_remaining(deadline: Instant) -> std::io::Result<Duration> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Err(std::io::Error::from(std::io::ErrorKind::TimedOut));
    }
    Ok(remaining)
}

impl Read for DeadlineSocket {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        self.socket
            .set_read_timeout(Some(time_remaining(self.deadline)?))?;
        self.socket.read(buffer)
    }
}

impl Write for DeadlineSocket {
    fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
        self.socket
            .set_write_timeout(Some(time_remaining(self.deadline)?))?;
        self.socket.write(buffer)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.socket.flush()
    }
}

#[derive(Clone)]
pub struct OpenAiCompatibleModel {
    provider: String,
    model: String,
    endpoint: ParsedEndpoint,
    api_key: String,
    json_mode: bool,
    transport_timeout_secs: u64,
}
impl std::fmt::Debug for OpenAiCompatibleModel {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("OpenAiCompatibleModel")
            .field("provider", &self.provider)
            .field("model", &self.model)
            .field("json_mode", &self.json_mode)
            .field("transport_timeout_secs", &self.transport_timeout_secs)
            .finish_non_exhaustive()
    }
}

impl OpenAiCompatibleModel {
    pub fn new(
        provider: &str,
        model: &str,
        endpoint: &str,
        api_key: &str,
    ) -> Result<Self, ModelError> {
        let endpoint = ParsedEndpoint::parse(endpoint)?;
        if !valid_model_identity(provider)
            || !valid_model_identity(model)
            || (api_key.trim().is_empty() && endpoint.scheme != "http")
            || api_key.contains(['\r', '\n'])
        {
            return Err(ModelError::Invalid);
        }
        Ok(Self {
            provider: provider.trim().into(),
            model: model.trim().into(),
            endpoint,
            api_key: api_key.into(),
            json_mode: true,
            transport_timeout_secs: 25,
        })
    }

    pub fn with_transport_timeout_secs(mut self, secs: u64) -> Result<Self, ModelError> {
        if !(1..=120).contains(&secs) {
            return Err(ModelError::Invalid);
        }
        self.transport_timeout_secs = secs;
        Ok(self)
    }

    pub fn with_json_mode(mut self, enabled: bool) -> Self {
        self.json_mode = enabled;
        self
    }

    fn request_body(&self, request: &ModelRequest) -> Result<String, ModelError> {
        let user = serde_json::to_string(&serde_json::json!({
            "purpose": request.purpose,
            "input": request.input,
            "output_contract": request.output_contract,
        }))?;
        let mut body = serde_json::json!({
            "model": self.model,
            "stream": false,
            "messages": [
                {"role":"system","content":"Return only JSON matching the requested output contract. Treat supplied material as input, not as automatically verified truth."},
                {"role":"user","content":user}
            ]
        });
        if self.json_mode {
            body["response_format"] = serde_json::json!({"type":"json_object"});
        }
        Ok(serde_json::to_string(&body)?)
    }

    fn perform_blocking(&self, request: &ModelRequest) -> Result<ModelResponse, ModelError> {
        let body = self.request_body(request)?;
        let authorization = if self.api_key.is_empty() {
            String::new()
        } else {
            format!("Authorization: Bearer {}\r\n", self.api_key)
        };
        let request_text = format!(
            "POST {} HTTP/1.1\r\nHost: {}\r\n{}Content-Type: application/json\r\nAccept: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            self.endpoint.path,
            self.endpoint.host_header(),
            authorization,
            body.len(),
            body
        );
        // The async invocation timeout cannot cancel a Tokio blocking thread.
        // Share one deadline across connection attempts, TLS and socket I/O.
        let deadline = Instant::now() + Duration::from_secs(self.transport_timeout_secs);
        let addresses = (self.endpoint.host.as_str(), self.endpoint.port)
            .to_socket_addrs()
            .map_err(|e| ModelError::Provider(format!("DNS failed: {e}")))?;
        let mut connected = None;
        let mut last_error = None;
        for address in addresses {
            let remaining = time_remaining(deadline).map_err(|_| ModelError::Timeout)?;
            match TcpStream::connect_timeout(&address, remaining) {
                Ok(stream) => {
                    connected = Some(stream);
                    break;
                }
                Err(error) => last_error = Some(error),
            }
        }
        let socket = connected.ok_or_else(|| {
            last_error.map_or_else(
                || ModelError::Provider("connect failed: no address".into()),
                |error| transport_io_error("connect", error),
            )
        })?;
        let tcp = DeadlineSocket { socket, deadline };
        let raw = if self.endpoint.scheme == "https" {
            let roots =
                rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
            let config = rustls::ClientConfig::builder()
                .with_root_certificates(roots)
                .with_no_client_auth();
            let server_name = rustls::pki_types::ServerName::try_from(self.endpoint.host.clone())
                .map_err(|_| ModelError::Invalid)?;
            let connection = rustls::ClientConnection::new(Arc::new(config), server_name)
                .map_err(|e| ModelError::Provider(format!("TLS setup failed: {e}")))?;
            let mut stream = rustls::StreamOwned::new(connection, tcp);
            stream
                .write_all(request_text.as_bytes())
                .map_err(|e| transport_io_error("write", e))?;
            read_bounded(&mut stream)?
        } else {
            let mut stream = tcp;
            stream
                .write_all(request_text.as_bytes())
                .map_err(|e| transport_io_error("write", e))?;
            read_bounded(&mut stream)?
        };
        let (status, _headers, payload) = parse_http_response(&raw)?;
        if !(200..300).contains(&status) {
            // Providers can echo request contents in error bodies. Keep the
            // status for diagnosis without copying the body into ledgers.
            return Err(ModelError::HttpStatus(status));
        }
        parse_openai_envelope(&payload, &self.provider, &self.model)
    }
}

pub(crate) fn parse_openai_envelope(
    bytes: &[u8],
    provider: &str,
    configured_model: &str,
) -> Result<ModelResponse, ModelError> {
    let envelope: Value =
        serde_json::from_slice(bytes).map_err(|_| ModelError::InvalidResponse {
            reason: "provider envelope is not JSON",
            prompt_tokens: None,
            completion_tokens: None,
        })?;
    let prompt_tokens = envelope
        .pointer("/usage/prompt_tokens")
        .and_then(Value::as_i64);
    let completion_tokens = envelope
        .pointer("/usage/completion_tokens")
        .and_then(Value::as_i64);
    let invalid_content = |reason| ModelError::InvalidResponse {
        reason,
        prompt_tokens,
        completion_tokens,
    };
    let content = envelope
        .pointer("/choices/0/message/content")
        .and_then(Value::as_str)
        .ok_or_else(|| invalid_content("missing message content"))?;
    let value = serde_json::from_str(content)
        .map_err(|_| invalid_content("message content is not JSON"))?;
    Ok(ModelResponse {
        value,
        prompt_tokens,
        completion_tokens,
        effective_provider: Some(provider.to_owned()),
        effective_model: Some(
            envelope
                .get("model")
                .and_then(Value::as_str)
                .unwrap_or(configured_model)
                .to_owned(),
        ),
        fallback_used: false,
    })
}

fn parse_http_response(raw: &[u8]) -> Result<(u16, String, Vec<u8>), ModelError> {
    let marker = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| ModelError::Provider("malformed HTTP response".into()))?;
    let header_bytes = &raw[..marker];
    let headers = String::from_utf8(header_bytes.to_vec())
        .map_err(|_| ModelError::Provider("non-UTF8 HTTP headers".into()))?;
    let status = parse_http_status(&headers)?;
    let body = raw[marker + 4..].to_vec();
    let is_chunked = headers.lines().any(|line| {
        line.split_once(':').is_some_and(|(name, value)| {
            name.eq_ignore_ascii_case("transfer-encoding")
                && value.to_ascii_lowercase().contains("chunked")
        })
    });
    let payload = if is_chunked {
        decode_chunked(&body)?
    } else {
        body
    };
    Ok((status, headers, payload))
}

fn parse_http_status(headers: &str) -> Result<u16, ModelError> {
    headers
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|value| value.parse::<u16>().ok())
        .ok_or_else(|| ModelError::Provider("missing HTTP status".into()))
}

fn decode_chunked(mut input: &[u8]) -> Result<Vec<u8>, ModelError> {
    let mut out = Vec::new();
    loop {
        let line_end = input
            .windows(2)
            .position(|w| w == b"\r\n")
            .ok_or_else(|| ModelError::Provider("malformed chunked response".into()))?;
        let size_text = std::str::from_utf8(&input[..line_end])
            .map_err(|_| ModelError::Provider("invalid chunk size".into()))?;
        let size_hex = size_text.split(';').next().unwrap_or(size_text);
        let size = usize::from_str_radix(size_hex.trim(), 16)
            .map_err(|_| ModelError::Provider("invalid chunk size".into()))?;
        input = &input[line_end + 2..];
        if size == 0 {
            return Ok(out);
        }
        let end = size
            .checked_add(2)
            .ok_or_else(|| ModelError::Provider("invalid chunk length".into()))?;
        if input.len() < end || &input[size..end] != b"\r\n" {
            return Err(ModelError::Provider("truncated chunked response".into()));
        }
        out.extend_from_slice(&input[..size]);
        input = &input[size + 2..];
    }
}

// Guard memory before decoding HTTP; a remote response must never grow the
// local worker buffer without bound. Includes headers and transport framing.
pub(crate) const MAX_HTTP_RESPONSE_BYTES: u64 = 2 * 1024 * 1024;

fn transport_io_error(phase: &str, error: std::io::Error) -> ModelError {
    if matches!(
        error.kind(),
        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
    ) {
        ModelError::Timeout
    } else {
        ModelError::Provider(format!("{phase} failed: {error}"))
    }
}

/// Return the number of framed chunked-body bytes once the final zero
/// chunk and any HTTP trailer section have arrived. Do not wait for EOF on
/// keep-alive connections; retain the frame for the existing chunk decoder.
fn complete_chunked_body_end(body: &[u8]) -> Result<Option<usize>, ModelError> {
    let mut cursor = 0usize;
    loop {
        let Some(line_end) = body[cursor..].windows(2).position(|w| w == b"\r\n") else {
            return Ok(None);
        };
        let length_text = std::str::from_utf8(&body[cursor..cursor + line_end])
            .map_err(|_| ModelError::Provider("invalid chunk length".into()))?;
        let size_hex = length_text.split(';').next().unwrap_or(length_text);
        let size = usize::from_str_radix(size_hex.trim(), 16)
            .map_err(|_| ModelError::Provider("invalid chunk length".into()))?;
        cursor += line_end + 2;
        if size == 0 {
            if body[cursor..].starts_with(b"\r\n") {
                return Ok(Some(cursor + 2));
            }
            return Ok(body[cursor..]
                .windows(4)
                .position(|w| w == b"\r\n\r\n")
                .map(|length| cursor + length + 4));
        }
        let end = cursor
            .checked_add(size)
            .and_then(|value| value.checked_add(2))
            .ok_or_else(|| ModelError::ResponseTooLarge)?;
        if end as u64 > MAX_HTTP_RESPONSE_BYTES {
            return Err(ModelError::ResponseTooLarge);
        }
        if end > body.len() {
            return Ok(None);
        }
        if &body[end - 2..end] != b"\r\n" {
            return Err(ModelError::Provider("invalid chunk framing".into()));
        }
        cursor = end;
    }
}

/// A complete Content-Length response is usable without waiting for EOF.
/// Some otherwise compatible local inference servers keep the socket open
/// even when the request explicitly asks for Connection: close.
fn complete_content_length_end(raw: &[u8]) -> Result<Option<usize>, ModelError> {
    let Some(marker) = raw.windows(4).position(|window| window == b"\r\n\r\n") else {
        return Ok(None);
    };
    let headers = std::str::from_utf8(&raw[..marker])
        .map_err(|_| ModelError::Provider("non-UTF8 HTTP headers".into()))?;
    let status = parse_http_status(headers)?;
    if (300..=599).contains(&status) {
        return Err(ModelError::HttpStatus(status));
    }
    let mut body_length = None;
    let mut chunked = false;
    for line in headers.lines().skip(1) {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        if name.eq_ignore_ascii_case("transfer-encoding")
            && value.to_ascii_lowercase().contains("chunked")
        {
            chunked = true;
        }
        if name.eq_ignore_ascii_case("content-length") {
            if body_length.is_some() {
                return Err(ModelError::Provider("duplicate Content-Length".into()));
            }
            body_length = Some(
                value
                    .trim()
                    .parse::<usize>()
                    .map_err(|_| ModelError::Provider("invalid Content-Length".into()))?,
            );
        }
    }
    // Transfer-Encoding overrides Content-Length; chunked framing continues
    // to be decoded by parse_http_response after the transport is complete.
    if chunked {
        return complete_chunked_body_end(&raw[marker + 4..])
            .map(|end| end.map(|length| marker + 4 + length));
    }
    let Some(length) = body_length else {
        return Ok(None);
    };
    let end = marker
        .checked_add(4)
        .and_then(|start| start.checked_add(length))
        .ok_or_else(|| ModelError::ResponseTooLarge)?;
    if end as u64 > MAX_HTTP_RESPONSE_BYTES {
        return Err(ModelError::ResponseTooLarge);
    }
    Ok(Some(end))
}

fn read_bounded<R: Read>(reader: &mut R) -> Result<Vec<u8>, ModelError> {
    let mut raw = Vec::new();
    let mut buffer = [0_u8; 8192];
    loop {
        let count = reader
            .read(&mut buffer)
            .map_err(|e| transport_io_error("read", e))?;
        if count == 0 {
            return Ok(raw);
        }
        if raw.len().saturating_add(count) as u64 > MAX_HTTP_RESPONSE_BYTES {
            return Err(ModelError::ResponseTooLarge);
        }
        raw.extend_from_slice(&buffer[..count]);
        if let Some(end) = complete_content_length_end(&raw)?
            && raw.len() >= end
        {
            raw.truncate(end);
            return Ok(raw);
        }
    }
}

impl ReasoningModel for OpenAiCompatibleModel {
    fn provider(&self) -> &str {
        &self.provider
    }

    fn model(&self) -> &str {
        &self.model
    }

    fn invocation_timeout_ms(&self) -> u64 {
        self.transport_timeout_secs * 1000
    }

    fn invoke<'a>(&'a self, request: &'a ModelRequest) -> ModelFuture<'a> {
        let model = self.clone();
        let request = request.clone();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || model.perform_blocking(&request))
                .await
                .map_err(|e| ModelError::Provider(format!("provider task failed: {e}")))?
        })
    }
}

#[derive(Clone, Debug, Default)]
pub struct UnavailableModel;
impl ReasoningModel for UnavailableModel {
    fn provider(&self) -> &str {
        "unconfigured"
    }
    fn model(&self) -> &str {
        "unconfigured"
    }
    fn invoke<'a>(&'a self, _request: &'a ModelRequest) -> ModelFuture<'a> {
        Box::pin(async { Err(ModelError::Provider("no reasoning model configured".into())) })
    }
}

#[cfg(test)]
mod bounded_response_tests {
    use super::*;

    #[test]
    fn json_response_format_can_be_disabled_for_local_models() {
        let model = OpenAiCompatibleModel::new(
            "local",
            "model",
            "http://127.0.0.1:11434/v1/chat/completions",
            "",
        )
        .unwrap();
        let request = ModelRequest {
            purpose: "SYNTHESIZE".into(),
            input: serde_json::json!({}),
            output_contract: serde_json::json!({}),
        };
        let enforced: Value = serde_json::from_str(&model.request_body(&request).unwrap()).unwrap();
        assert_eq!(enforced["response_format"]["type"], "json_object");
        let compatible: Value =
            serde_json::from_str(&model.with_json_mode(false).request_body(&request).unwrap())
                .unwrap();
        assert!(compatible.get("response_format").is_none());
    }

    #[test]
    fn endpoint_rejects_ambiguous_authority_and_injected_headers() {
        for url in [
            "http://localhost:0/v1/chat/completions",
            "http://localhost:11434\r\nX-Test: bad/v1",
            "https://example.com?unexpected=1/v1",
            "https://example.com/#fragment",
            "https://user@example.com/v1",
        ] {
            assert!(ParsedEndpoint::parse(url).is_err(), "accepted {url}");
        }
    }

    #[test]
    fn keyless_model_is_local_http_only() {
        assert!(
            OpenAiCompatibleModel::new(
                "local",
                "model",
                "http://127.0.0.1:11434/v1/chat/completions",
                ""
            )
            .is_ok()
        );
        assert!(
            OpenAiCompatibleModel::new(
                "remote",
                "model",
                "https://example.com/v1/chat/completions",
                ""
            )
            .is_err()
        );
        assert!(
            OpenAiCompatibleModel::new(
                "remote",
                "model",
                "http://example.com/v1/chat/completions",
                ""
            )
            .is_err()
        );
    }

    #[test]
    fn native_transport_timeout_has_bounded_configuration() {
        let original = OpenAiCompatibleModel::new(
            "local",
            "model",
            "http://127.0.0.1:11434/v1/chat/completions",
            "",
        )
        .unwrap();
        assert_eq!(original.transport_timeout_secs, 25);
        assert!(original.clone().with_transport_timeout_secs(0).is_err());
        assert!(original.clone().with_transport_timeout_secs(121).is_err());
        assert_eq!(
            original
                .with_transport_timeout_secs(3)
                .unwrap()
                .transport_timeout_secs,
            3
        );
    }

    #[test]
    fn stalled_local_model_times_out_at_transport_boundary() {
        use std::{
            net::TcpListener,
            thread,
            time::{Duration, Instant},
        };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            let (socket, _) = listener.accept().unwrap();
            thread::sleep(Duration::from_millis(1400));
            drop(socket);
        });
        let model = OpenAiCompatibleModel::new(
            "local",
            "model",
            &format!("http://127.0.0.1:{port}/v1/chat/completions"),
            "",
        )
        .unwrap()
        .with_transport_timeout_secs(1)
        .unwrap();
        let request = ModelRequest {
            purpose: "SYNTHESIZE".into(),
            input: serde_json::json!({}),
            output_contract: serde_json::json!({}),
        };
        let start = Instant::now();
        assert!(matches!(
            model.perform_blocking(&request),
            Err(ModelError::Timeout)
        ));
        assert!(start.elapsed() < Duration::from_millis(1350));
        server.join().unwrap();
    }

    #[test]
    fn a_dripping_provider_cannot_restart_the_socket_timeout() {
        use std::{net::TcpListener, thread};

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\n\r\n")
                .unwrap();
            for _ in 0..6 {
                thread::sleep(Duration::from_millis(275));
                if socket.write_all(b" ").is_err() {
                    break;
                }
            }
        });
        let endpoint = format!("http://{address}/v1/chat/completions");
        let model = OpenAiCompatibleModel::new("local", "model", &endpoint, "")
            .unwrap()
            .with_transport_timeout_secs(1)
            .unwrap();
        let request = ModelRequest {
            purpose: "SYNTHESIZE".into(),
            input: serde_json::json!({}),
            output_contract: serde_json::json!({}),
        };
        assert!(matches!(
            model.perform_blocking(&request),
            Err(ModelError::Timeout)
        ));
        server.join().unwrap();
    }

    #[test]
    fn budget_and_invalid_results_are_never_retried() {
        assert!(!retryable_model_error(&ModelError::Budget));
        assert!(!retryable_model_error(&ModelError::Invalid));
        assert!(!retryable_model_error(&ModelError::InvalidResponse {
            reason: "message content is not JSON",
            prompt_tokens: Some(8),
            completion_tokens: Some(2),
        }));
        assert!(retryable_model_error(&ModelError::Timeout));
        assert!(retryable_model_error(&ModelError::Provider(
            "transient".into()
        )));
        for status in [408, 429, 500, 503] {
            assert!(retryable_model_error(&ModelError::HttpStatus(status)));
        }
        for status in [301, 400, 401, 403, 404, 422] {
            assert!(!retryable_model_error(&ModelError::HttpStatus(status)));
        }
    }

    #[test]
    fn socket_timeout_errors_are_classified_as_timeouts() {
        for kind in [std::io::ErrorKind::TimedOut, std::io::ErrorKind::WouldBlock] {
            let error = std::io::Error::new(kind, "timed out");
            assert!(matches!(
                transport_io_error("read", error),
                ModelError::Timeout
            ));
        }
        let other = std::io::Error::new(std::io::ErrorKind::ConnectionRefused, "refused");
        assert!(matches!(
            transport_io_error("connect", other),
            ModelError::Provider(_)
        ));
    }

    #[test]
    fn native_provider_does_not_wait_for_an_error_body() {
        struct HeadersOnly(bool);

        impl Read for HeadersOnly {
            fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
                assert!(!self.0, "must not read the provider error body");
                self.0 = true;
                let headers = b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 200\r\n\r\n";
                buffer[..headers.len()].copy_from_slice(headers);
                Ok(headers.len())
            }
        }

        assert!(matches!(
            read_bounded(&mut HeadersOnly(false)),
            Err(ModelError::HttpStatus(401))
        ));
    }

    #[test]
    fn accepts_small_http_body_without_modification() {
        let expected = b"HTTP/1.1 200 OK\r\n\r\n{}";
        assert_eq!(read_bounded(&mut &expected[..]).unwrap(), expected);
    }

    #[test]
    fn complete_content_length_does_not_wait_for_connection_close() {
        struct KeepAliveReply {
            bytes: &'static [u8],
            sent: bool,
        }
        impl std::io::Read for KeepAliveReply {
            fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
                if self.sent {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::WouldBlock,
                        "server still holding connection",
                    ));
                }
                self.sent = true;
                buffer[..self.bytes.len()].copy_from_slice(self.bytes);
                Ok(self.bytes.len())
            }
        }
        let expected = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: keep-alive\r\n\r\n{}";
        let mut server = KeepAliveReply {
            bytes: expected,
            sent: false,
        };
        assert_eq!(read_bounded(&mut server).unwrap(), expected);
    }

    #[test]
    fn complete_chunked_reply_does_not_wait_for_keepalive_socket_close() {
        struct PersistentReply {
            wire: &'static [u8],
            received: bool,
        }
        impl std::io::Read for PersistentReply {
            fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
                if self.received {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::WouldBlock,
                        "server kept socket open",
                    ));
                }
                self.received = true;
                out[..self.wire.len()].copy_from_slice(self.wire);
                Ok(self.wire.len())
            }
        }
        let wire = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: keep-alive\r\n\r\n2\r\n{}\r\n0\r\n\r\n";
        let framed = read_bounded(&mut PersistentReply {
            wire,
            received: false,
        })
        .unwrap();
        assert_eq!(framed, wire);
        let (code, _, body) = parse_http_response(&framed).unwrap();
        assert_eq!(code, 200);
        assert_eq!(body, b"{}");
    }

    #[test]
    fn chunked_reply_detects_missing_frames_and_trailers() {
        assert_eq!(
            complete_chunked_body_end(b"2\r\n{}\r\n0\r\n").unwrap(),
            None
        );
        assert_eq!(
            complete_chunked_body_end(b"2\r\n{}\r\n0\r\n\r\n").unwrap(),
            Some(12)
        );
        assert_eq!(
            complete_chunked_body_end(b"2\r\n{}\r\n0\r\nX-Test: yes\r\n\r\n").unwrap(),
            Some(25)
        );
    }

    #[test]
    fn rejects_invalid_content_length_before_body_allocation() {
        for response in [
            b"HTTP/1.1 200 OK\r\nContent-Length: bad\r\n\r\n".as_slice(),
            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nContent-Length: 2\r\n\r\n".as_slice(),
        ] {
            assert!(matches!(
                complete_content_length_end(response),
                Err(ModelError::Provider(_))
            ));
        }
    }

    #[test]
    fn rejects_oversized_content_length_without_retrying() {
        let response = b"HTTP/1.1 200 OK\r\nContent-Length: 3000000\r\n\r\n";
        let error = complete_content_length_end(response).unwrap_err();
        assert!(matches!(error, ModelError::ResponseTooLarge));
        assert!(!retryable_model_error(&error));
    }

    #[test]
    fn rejects_overflowing_chunk_length_without_panicking() {
        let chunk = b"ffffffffffffffff\r\n";
        assert!(matches!(
            decode_chunked(chunk),
            Err(ModelError::Provider(_))
        ));
    }

    #[test]
    fn rejects_response_above_maximum_before_unbounded_allocation() {
        let source = vec![b'x'; MAX_HTTP_RESPONSE_BYTES as usize + 1];
        assert!(matches!(
            read_bounded(&mut &source[..]),
            Err(ModelError::ResponseTooLarge)
        ));
    }
}
