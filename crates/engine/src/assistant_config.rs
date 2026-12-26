//! Assistant provider settings, secrets and model calls on the shared Craft AI layer.
//!
//! Connections and the chosen model live in a `craft-ai-core` `StoreFile` (through
//! `craft-ai-native`'s `SharedStore`), API keys are kept in the shared secret store
//! (`craft-ai-native::secrets::standard_store`: environment, OS keychain, then the encrypted
//! file), and model calls go through `craft-ai-client`'s `AiClient` / `ProviderFactory`
//! (whose OpenAI-compatible adapter serves both OpenAI-compatible endpoints and local Ollama).
//! Nothing in the connection file holds a key; the model tool calls use `craft_ai_core`'s
//! `Event::ToolCall` and `Request::params["tools"]`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use craft_ai_client::{AiClient, ConnectionManager, ProviderFactory, RoleStatus, ToolDesk};
use craft_ai_core::job::Event;
use craft_ai_core::{
    AppId, Backoff, Billing, CapabilityId, ConnectionDraft, ConnectionId, Disclosure, Features, InputRole, JobState, Locality, ModelId, ModelInfo,
    Payload, Request, Role, RoleId, SecretRef, SecretString,
};
use craft_ai_native::ConsentFile;
use craft_ai_native::secrets::{MemoryStore, SecretStore, standard_store};
use craft_ai_native::shared::SharedStore;
use serde::{Deserialize, Serialize};

/// The app id the shared AI layer records for GridCraft.
pub const APP_ID: &str = "gridcraft";
/// The role id the Assistant registers with the shared tool desk.
pub const ROLE_ID: &str = "assistant";
/// OpenAI-compatible default model (works with an `opencode-go` endpoint).
pub const DEFAULT_MODEL: &str = "opencode-go/deepseek-v4.1-flash";
/// OpenAI-compatible default base URL (the `opencode-go` gateway; editable in the pane).
pub const OPENAI_BASE_URL: &str = "https://opencode.ai/zen/go/v1";
/// Local Ollama's OpenAI-compatible base URL.
pub const OLLAMA_BASE_URL: &str = "http://localhost:11434/v1";
/// Local Ollama's default model name.
pub const OLLAMA_MODEL: &str = "llama3.2";
/// Connection file inside GridCraft's settings folder.
pub const CONNECTIONS_FILE: &str = "assistant-connections.json";
/// This app's consent ledger inside GridCraft's settings folder.
pub const CONSENT_FILE: &str = "assistant-consent.json";

/// Which provider form / connection a setting belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProviderKind {
    OpenAiCompatible,
    Ollama,
}

impl ProviderKind {
    pub const ALL: [Self; 2] = [Self::OpenAiCompatible, Self::Ollama];

    pub fn label(self) -> &'static str {
        match self {
            Self::OpenAiCompatible => "OpenAI-compatible",
            Self::Ollama => "Local Ollama",
        }
    }

    /// The connection id (the slug of the fixed label) so editing a provider keeps its key slot.
    pub fn connection_id(self) -> &'static str {
        match self {
            Self::OpenAiCompatible => "openai-compatible",
            Self::Ollama => "local-ollama",
        }
    }

    /// Adapter name in `craft-ai-client`'s factory (`ollama` and `openai-compatible` both use
    /// the OpenAI-compatible HTTP adapter).
    pub fn provider(self) -> &'static str {
        match self {
            Self::OpenAiCompatible => "openai-compatible",
            Self::Ollama => "ollama",
        }
    }

    pub fn default_base_url(self) -> &'static str {
        match self {
            Self::OpenAiCompatible => OPENAI_BASE_URL,
            Self::Ollama => OLLAMA_BASE_URL,
        }
    }

    pub fn default_model(self) -> &'static str {
        match self {
            Self::OpenAiCompatible => DEFAULT_MODEL,
            Self::Ollama => OLLAMA_MODEL,
        }
    }

    pub fn needs_key(self) -> bool {
        matches!(self, Self::OpenAiCompatible)
    }

    pub fn from_connection(connection: &craft_ai_core::Connection) -> Option<Self> {
        match connection.id.as_str() {
            "openai-compatible" => Some(Self::OpenAiCompatible),
            "local-ollama" => Some(Self::Ollama),
            other if other.starts_with("openai") => Some(Self::OpenAiCompatible),
            other if other.starts_with("ollama") || other.contains("ollama") => Some(Self::Ollama),
            _ => None,
        }
    }
}

/// A snapshot of the active Assistant provider for the pane and smoke checks.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderStatus {
    pub kind: Option<ProviderKind>,
    pub label: String,
    pub base_url: String,
    pub model: String,
    pub has_key: bool,
    pub active: bool,
    pub ready: bool,
    pub status: String,
    pub remote: bool,
    pub consent_needed: bool,
}

/// One tool call returned by the model.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ModelToolCall {
    pub name: String,
    pub arguments: String,
}

/// What one model step returned.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ChatReply {
    pub text: String,
    pub tool_calls: Vec<ModelToolCall>,
}

/// Why a model step did not answer. `needs_consent` is true when the shared layer's consent
/// ledger has no agreement for the configured destination yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatFailure {
    pub message: String,
    pub needs_consent: bool,
    pub destination: Option<String>,
}

impl ChatFailure {
    fn message(message: impl Into<String>) -> Self {
        Self { message: message.into(), needs_consent: false, destination: None }
    }
}

/// Result of the no-network Assistant config smoke check.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SmokeCheck {
    pub openai_ready: bool,
    pub ollama_ready: bool,
    pub secret_not_in_config: bool,
    pub default_model: String,
    pub ollama_base_url: String,
    pub secret_store: String,
}

pub fn app_id() -> Result<AppId, String> {
    AppId::new(APP_ID).map_err(|e| e.to_string())
}

pub fn role() -> Result<Role, String> {
    let id = RoleId::new(ROLE_ID).map_err(|e| e.to_string())?;
    let capability = CapabilityId::parse("text.complete").map_err(|e| e.to_string())?;
    Ok(Role { id, label: "Assistant".into(), capability, inputs: vec![InputRole::System, InputRole::Prompt] })
}

/// A model declaration with the single capability the Assistant uses: text completion with
/// tool calls and streaming.
pub fn model_info(model: &str) -> Result<ModelInfo, String> {
    let id = ModelId::new(model.trim()).map_err(|e| format!("model id: {e}"))?;
    let capability = CapabilityId::parse("text.complete").map_err(|e| e.to_string())?;
    let spec = craft_ai_core::CapabilitySpec::new(capability)
        .accepting(InputRole::System, 1)
        .accepting(InputRole::Prompt, 64)
        .requiring(InputRole::Prompt)
        .with_features(Features { streaming: true, tools: true, structured_output: false });
    Ok(ModelInfo::new(id, model.trim()).with(spec))
}

pub fn store_path(settings_dir: &Path) -> PathBuf {
    settings_dir.join(CONNECTIONS_FILE)
}

pub fn consent_path(settings_dir: &Path) -> PathBuf {
    settings_dir.join(CONSENT_FILE)
}

pub fn shared_store(settings_dir: &Path) -> SharedStore {
    SharedStore::new(store_path(settings_dir))
}

pub fn consent_file(settings_dir: &Path) -> ConsentFile {
    ConsentFile::new(consent_path(settings_dir))
}

/// The standard secret store: environment (`CRAFT_AI_SECRET_<REF>`), OS keychain, then the
/// passphrase-encrypted file (locked until a host supplies a passphrase).
pub fn standard_secrets() -> Arc<dyn SecretStore> {
    Arc::new(standard_store(None))
}

/// The app-facing shared AI client for this settings folder and secret store.
pub fn client_with(settings_dir: &Path, secrets: Arc<dyn SecretStore>) -> Result<AiClient, String> {
    let app = app_id()?;
    Ok(AiClient::new(app, shared_store(settings_dir), secrets).with_factory(ProviderFactory::standard()).with_retries(Backoff::NEVER, Backoff::NEVER))
}

fn ensure_role(settings_dir: &Path, secrets: Arc<dyn SecretStore>, role: &Role) -> Result<(), String> {
    let shared = shared_store(settings_dir);
    let store = shared.load().map_err(|e| e.to_string())?;
    if store.custom_tools.iter().any(|tool| tool.id == role.id) {
        return Ok(());
    }
    let client = client_with(settings_dir, secrets)?;
    let desk = ToolDesk::new(client, shared, Some(consent_file(settings_dir)));
    match desk.register_tool(role.clone()) {
        Ok(()) => Ok(()),
        // Another process registered the same declaration between our read and write.
        Err(e) if e.message.contains("already in use") => Ok(()),
        Err(e) => Err(e.message),
    }
}

/// Saves (or updates) one provider connection and makes it the Assistant's chosen provider.
///
/// The API key is written only to the secret store; the connection file holds its `SecretRef`.
/// An empty `api_key` keeps the saved key when editing an existing connection.
pub fn save_provider(
    settings_dir: &Path,
    secrets: Arc<dyn SecretStore>,
    kind: ProviderKind,
    base_url: &str,
    model: &str,
    api_key: Option<&str>,
) -> Result<ProviderStatus, String> {
    let base_url = base_url.trim();
    if base_url.is_empty() {
        return Err("Enter the provider base URL.".into());
    }
    let model = model.trim();
    if model.is_empty() {
        return Err("Enter the model name.".into());
    }
    let info = model_info(model)?;
    let expected_id = ConnectionId::new(kind.connection_id()).map_err(|e| e.to_string())?;
    let shared = shared_store(settings_dir);
    let existing = shared.load().map_err(|e| e.to_string())?;
    let mut draft = match existing.connections.iter().find(|c| c.id == expected_id) {
        Some(connection) => ConnectionDraft::from_connection(connection),
        None => {
            let mut draft = ConnectionDraft::default();
            draft.label = kind.label().to_string();
            draft.provider = kind.provider().to_string();
            draft.enabled = true;
            draft
        }
    };
    draft.label = kind.label().to_string();
    draft.provider = kind.provider().to_string();
    draft.endpoint = base_url.to_string();
    draft.billing = if kind == ProviderKind::Ollama { Billing::Free } else { Billing::Unknown };
    draft.uses_key = kind.needs_key();
    if let Some(key) = api_key.map(str::trim).filter(|k| !k.is_empty()) {
        draft.key = key.to_string();
    }
    let address = draft.endpoint.clone();
    if !draft.set_models(&address, vec![info]) {
        return Err("the provider address changed while saving; try again".into());
    }
    let manager = ConnectionManager::new(shared.clone(), secrets.clone());
    let saved = manager.save(&draft).map_err(|e| e.to_string())?;
    if let Some(warning) = saved.warning {
        log::warn!("assistant provider saved with a warning: {warning}");
    }

    let role = role()?;
    ensure_role(settings_dir, secrets.clone(), &role)?;
    let client = client_with(settings_dir, secrets.clone())?;
    let desk = ToolDesk::new(client, shared, Some(consent_file(settings_dir)));
    let model_id = ModelId::new(model).map_err(|e| e.to_string())?;
    desk.choose(&role, &saved.id, &model_id).map_err(|e| e.message)?;
    load_status(settings_dir, secrets)
}

/// Loads the active provider's settings and current shared-layer status without sending a request.
pub fn load_status(settings_dir: &Path, secrets: Arc<dyn SecretStore>) -> Result<ProviderStatus, String> {
    let shared = shared_store(settings_dir);
    let store = shared.load().map_err(|e| e.to_string())?;
    let role = role()?;
    let app = app_id()?;
    let binding = store
        .apps
        .get(&app)
        .and_then(|settings| settings.overrides.iter().find(|b| b.role == role.id))
        .or_else(|| store.defaults.iter().find(|b| b.role == role.id));
    let mut status = ProviderStatus {
        kind: None,
        label: String::new(),
        base_url: String::new(),
        model: String::new(),
        has_key: false,
        active: false,
        ready: false,
        status: "Not configured".into(),
        remote: false,
        consent_needed: false,
    };
    let Some(binding) = binding else { return Ok(status) };
    let Some(connection) = store.connections.iter().find(|c| c.id == binding.connection) else {
        status.status = "The selected provider is missing.".into();
        return Ok(status);
    };
    status.kind = ProviderKind::from_connection(connection);
    status.label = connection.label.clone();
    status.base_url = connection.endpoint.clone().unwrap_or_default();
    status.model = binding.model.to_string();
    status.active = true;
    let has_key =
        connection.auth.secret_ref().is_some_and(|secret_ref| secrets.get(secret_ref).ok().flatten().is_some_and(|secret| !secret.is_empty()));
    status.has_key = has_key;
    status.remote = Disclosure::locality_for(connection) == Locality::Remote;
    let client = client_with(settings_dir, secrets)?;
    match client.status(&role) {
        RoleStatus::Ready(ready) => {
            status.ready = true;
            status.status = format!("Ready: {} ({})", ready.model_label, ready.connection_label);
        }
        RoleStatus::Unavailable { reason } => {
            status.ready = false;
            status.status = reason;
        }
    }
    if status.ready {
        let consent = consent_file(settings_dir).load_or_empty();
        if let Ok(plan) = client.plan(&role, sample_request(&role)?) {
            status.consent_needed = plan.needs_consent(&consent);
        }
        // Local connections need no agreement.
        if !status.remote {
            status.consent_needed = false;
        }
    }
    Ok(status)
}

fn sample_request(role: &Role) -> Result<Request, String> {
    Ok(Request::new(role.capability.clone()).with_input(InputRole::System, Payload::text("")).with_input(InputRole::Prompt, Payload::text("")))
}

/// Grants or revokes this app's agreement to send text to the active provider. Returns whether
/// agreement is still needed afterwards (a local connection needs none).
pub fn set_consent(settings_dir: &Path, secrets: Arc<dyn SecretStore>, allow: bool) -> Result<bool, String> {
    let client = client_with(settings_dir, secrets)?;
    let app = app_id()?;
    let role = role()?;
    let plan = client.plan(&role, sample_request(&role)?).map_err(|e| e.message)?;
    let file = consent_file(settings_dir);
    let mut ledger = file.load_or_empty();
    if allow {
        ledger.grant(plan.disclosure());
    } else {
        ledger.revoke(&app, &plan.disclosure().connection);
    }
    file.save(&ledger).map_err(|e| e.message)?;
    Ok(plan.needs_consent(&ledger))
}

/// Runs one non-streaming text completion step through the shared AI client, forwarding the
/// Assistant tool declarations. The key is read by the shared layer only inside `start`.
pub fn chat(settings_dir: &Path, system_prompt: &str, prompt: &str, tools: Option<serde_json::Value>) -> Result<ChatReply, ChatFailure> {
    chat_with_secrets(settings_dir, standard_secrets(), system_prompt, prompt, tools)
}

fn chat_with_secrets(
    settings_dir: &Path,
    secrets: Arc<dyn SecretStore>,
    system_prompt: &str,
    prompt: &str,
    tools: Option<serde_json::Value>,
) -> Result<ChatReply, ChatFailure> {
    let client = client_with(settings_dir, secrets).map_err(ChatFailure::message)?;
    let role = role().map_err(ChatFailure::message)?;
    let mut request = Request::new(role.capability.clone())
        .with_input(InputRole::System, Payload::text(system_prompt))
        .with_input(InputRole::Prompt, Payload::text(prompt));
    if let Some(tools) = tools.filter(|t| t.as_array().is_some_and(|a| !a.is_empty())) {
        request = request.with_param("tools", tools);
    }
    let plan = client.plan(&role, request).map_err(|e| ChatFailure::message(e.message))?;
    let ledger = consent_file(settings_dir).load_or_empty();
    if plan.needs_consent(&ledger) {
        let destination = plan.disclosure().destination.clone();
        return Err(ChatFailure {
            message: format!("Sending to {destination} needs your agreement first. Allow it in the Assistant settings."),
            needs_consent: true,
            destination: Some(destination),
        });
    }
    let job = client.start(&plan, &ledger).map_err(|e| ChatFailure::message(e.message))?;
    let finished = job.wait(Duration::from_millis(25), Duration::from_secs(600)).map_err(|e| ChatFailure::message(e.message))?;
    match finished.state {
        JobState::Succeeded => {}
        JobState::Failed { error } => return Err(ChatFailure::message(error.message)),
        JobState::Cancelled => return Err(ChatFailure::message("The assistant stopped before the model answered.")),
        other => return Err(ChatFailure::message(format!("unexpected model state: {other:?}"))),
    }
    let mut text = String::new();
    let mut tool_calls = Vec::new();
    for event in finished.events {
        match event {
            Event::TextDelta { text: delta } => text.push_str(&delta),
            Event::Output(output) => {
                if let Payload::Text { text: output_text } = output.payload {
                    text.push_str(&output_text);
                }
            }
            Event::ToolCall { name, arguments } => tool_calls.push(ModelToolCall { name, arguments }),
            Event::Notice { .. } => {}
        }
    }
    Ok(ChatReply { text: text.trim().to_string(), tool_calls })
}

/// A unique suffix for temporary files, without reading the clock (safe on wasm).
fn temp_stamp() -> u128 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    (u128::from(std::process::id()) << 32) | u128::from(NEXT.fetch_add(1, Ordering::Relaxed))
}

/// Tests connectivity to an OpenAI-compatible endpoint with `key` without saving it or logging
/// it. Returns the number of models the server listed.
pub fn connectivity_check(base_url: &str, model: &str, key: &str) -> Result<usize, String> {
    if key.trim().is_empty() {
        return Err("no key was provided".into());
    }
    let kind = ProviderKind::OpenAiCompatible;
    let mut draft = ConnectionDraft::default();
    draft.label = kind.label().to_string();
    draft.provider = kind.provider().to_string();
    draft.endpoint = base_url.trim().to_string();
    draft.uses_key = true;
    draft.key = key.trim().to_string();
    let address = draft.endpoint.clone();
    if !draft.set_models(&address, vec![model_info(model)?]) {
        return Err("bad endpoint".into());
    }
    let temp = std::env::temp_dir().join(format!("gridcraft-assistant-connectivity-{}.json", temp_stamp()));
    let manager = ConnectionManager::new(SharedStore::new(temp), Arc::new(MemoryStore::new()));
    let report = manager.test_draft(&draft).map_err(|e| e.message)?;
    Ok(report.models.len())
}

/// No-network smoke check of the provider settings and secret store, on a temporary folder only.
pub fn smoke_check() -> Result<SmokeCheck, String> {
    let dir = std::env::temp_dir().join(format!("gridcraft-assistant-smoke-{}", temp_stamp()));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let secrets: Arc<dyn SecretStore> = Arc::new(MemoryStore::new());
    let key = "smoke-not-a-real-key";
    let openai = save_provider(&dir, secrets.clone(), ProviderKind::OpenAiCompatible, OPENAI_BASE_URL, DEFAULT_MODEL, Some(key));
    let openai_ready = openai.as_ref().is_ok_and(|s| s.ready && s.kind == Some(ProviderKind::OpenAiCompatible));
    let config_text = std::fs::read_to_string(store_path(&dir)).unwrap_or_default();
    let secret_not_in_config = !config_text.contains(key);
    let ollama = save_provider(&dir, secrets.clone(), ProviderKind::Ollama, OLLAMA_BASE_URL, OLLAMA_MODEL, None);
    let ollama_ready = ollama.as_ref().is_ok_and(|s| s.ready && s.kind == Some(ProviderKind::Ollama));
    let result = (|| -> Result<SmokeCheck, String> {
        if !openai_ready {
            return Err(format!(
                "OpenAI-compatible provider not ready: {:?}",
                openai.as_ref().err().or_else(|| openai.as_ref().ok().map(|s| &s.status))
            ));
        }
        if !secret_not_in_config {
            return Err("the API key leaked into the connection file".into());
        }
        let store = shared_store(&dir).load().map_err(|e| e.to_string())?;
        let key_kept = store
            .connections
            .iter()
            .any(|c| c.auth.secret_ref().and_then(|r: &SecretRef| secrets.get(r).ok().flatten()).is_some_and(|s: SecretString| s.expose() == key));
        if !key_kept {
            return Err("the API key was not stored in the secret store".into());
        }
        if !ollama_ready {
            return Err(format!("Ollama provider not ready: {:?}", ollama.as_ref().err().or_else(|| ollama.as_ref().ok().map(|s| &s.status))));
        }
        let status = load_status(&dir, secrets.clone())?;
        if status.kind != Some(ProviderKind::Ollama) || status.base_url != OLLAMA_BASE_URL || status.model != OLLAMA_MODEL {
            return Err(format!("unexpected active provider: {status:?}"));
        }
        let _ = std::fs::remove_dir_all(&dir);
        Ok(SmokeCheck {
            openai_ready,
            ollama_ready,
            secret_not_in_config,
            default_model: DEFAULT_MODEL.into(),
            ollama_base_url: OLLAMA_BASE_URL.into(),
            secret_store: secrets.name().into(),
        })
    })();
    let _ = std::fs::remove_dir_all(&dir);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft_ai_client::KeyState;
    use craft_ai_core::ErrorKind;

    fn temp_dir(label: &str) -> Result<PathBuf, String> {
        let dir = std::env::temp_dir().join(format!("gridcraft-assistant-config-{label}-{}", super::temp_stamp()));
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        Ok(dir)
    }

    #[test]
    fn provider_settings_keep_keys_out_of_the_config_and_default_to_opencode_go_and_ollama() -> Result<(), String> {
        let dir = temp_dir("settings")?;
        let secrets: Arc<dyn SecretStore> = Arc::new(MemoryStore::new());
        let key = "unit-test-secret-key";
        let openai = save_provider(&dir, secrets.clone(), ProviderKind::OpenAiCompatible, OPENAI_BASE_URL, DEFAULT_MODEL, Some(key))?;
        assert_eq!(openai.kind, Some(ProviderKind::OpenAiCompatible));
        assert_eq!(openai.model, DEFAULT_MODEL);
        assert!(openai.ready, "{}", openai.status);
        assert!(openai.has_key);
        assert!(openai.remote);
        assert!(openai.consent_needed, "a fresh remote provider needs agreement before sending");
        let config = std::fs::read_to_string(store_path(&dir)).map_err(|e| e.to_string())?;
        assert!(!config.contains(key), "key leaked into config: {config}");
        assert!(config.contains("secret"), "config keeps only a secret reference: {config}");
        let store = shared_store(&dir).load().map_err(|e| e.to_string())?;
        let connection = store
            .connections
            .iter()
            .find(|c| c.id.as_str() == ProviderKind::OpenAiCompatible.connection_id())
            .ok_or("OpenAI-compatible connection missing")?;
        let secret_ref = connection.auth.secret_ref().ok_or("missing secret ref")?;
        let stored = secrets.get(secret_ref).map_err(|e| e.message)?.ok_or("secret not stored")?;
        assert_eq!(stored.expose(), key);
        assert!(store.custom_tools.iter().any(|t| t.id.as_str() == ROLE_ID), "assistant role registered");

        // Editing without a new key keeps the saved key.
        let edited = save_provider(&dir, secrets.clone(), ProviderKind::OpenAiCompatible, OPENAI_BASE_URL, DEFAULT_MODEL, None)?;
        assert!(edited.has_key && edited.ready, "{}", edited.status);

        // Ollama is local, needs no key and becomes the active provider.
        let ollama = save_provider(&dir, secrets.clone(), ProviderKind::Ollama, OLLAMA_BASE_URL, OLLAMA_MODEL, None)?;
        assert_eq!(ollama.kind, Some(ProviderKind::Ollama));
        assert_eq!(ollama.base_url, OLLAMA_BASE_URL);
        assert!(ollama.ready && !ollama.has_key && !ollama.remote && !ollama.consent_needed, "{ollama:?}");

        // A remote plain-http endpoint is refused by the shared contract.
        let bad = save_provider(&dir, secrets, ProviderKind::OpenAiCompatible, "http://example.com/v1", DEFAULT_MODEL, Some("x"));
        assert!(bad.is_err(), "remote plain http must be refused");
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn remote_sending_requires_and_records_consent() -> Result<(), String> {
        let dir = temp_dir("consent")?;
        let secrets: Arc<dyn SecretStore> = Arc::new(MemoryStore::new());
        save_provider(&dir, secrets.clone(), ProviderKind::OpenAiCompatible, OPENAI_BASE_URL, DEFAULT_MODEL, Some("k-123"))?;
        let status = load_status(&dir, secrets.clone())?;
        assert!(status.consent_needed, "remote provider starts without agreement");
        // Granting clears the need; the shared layer still holds the ledger on disk.
        let still_needed = set_consent(&dir, secrets.clone(), true)?;
        assert!(!still_needed);
        let status = load_status(&dir, secrets)?;
        assert!(!status.consent_needed);
        let ledger = consent_file(&dir).load_or_empty();
        assert!(!ledger.records.is_empty(), "agreement recorded");
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn smoke_check_validates_providers_and_secret_store_without_network() -> Result<(), String> {
        let report = smoke_check()?;
        assert!(report.openai_ready && report.ollama_ready && report.secret_not_in_config);
        assert_eq!(report.default_model, DEFAULT_MODEL);
        assert_eq!(report.ollama_base_url, OLLAMA_BASE_URL);
        Ok(())
    }

    #[test]
    fn model_info_accepts_the_opencode_go_model_and_rejects_bad_ids() -> Result<(), String> {
        let info = model_info(DEFAULT_MODEL)?;
        assert_eq!(info.id.as_str(), "opencode-go/deepseek-v4.1-flash");
        let capability = CapabilityId::parse("text.complete").map_err(|e| e.to_string())?;
        let spec = info.spec_for(&capability).ok_or("missing text capability")?;
        assert!(spec.features.tools && spec.features.streaming);
        assert!(model_info("has space").is_err());
        Ok(())
    }

    #[test]
    fn key_state_reports_saved_key() -> Result<(), String> {
        let dir = temp_dir("key-state")?;
        let secrets: Arc<dyn SecretStore> = Arc::new(MemoryStore::new());
        save_provider(&dir, secrets.clone(), ProviderKind::OpenAiCompatible, OPENAI_BASE_URL, DEFAULT_MODEL, Some("k-abc"))?;
        let manager = ConnectionManager::new(shared_store(&dir), secrets);
        let views = manager.views().map_err(|e| e.message)?;
        let view = views.iter().find(|v| v.connection.id.as_str() == ProviderKind::OpenAiCompatible.connection_id()).ok_or("missing view")?;
        assert_eq!(view.key, KeyState::Saved);
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn bad_provider_inputs_are_errors_not_panics() {
        assert!(model_info("").is_err());
        let dir = std::env::temp_dir().join("gridcraft-assistant-bad-input-test");
        let secrets: Arc<dyn SecretStore> = Arc::new(MemoryStore::new());
        assert!(save_provider(&dir, secrets.clone(), ProviderKind::OpenAiCompatible, "https://example.com/v1", DEFAULT_MODEL, None).is_err());
        assert!(save_provider(&dir, secrets, ProviderKind::OpenAiCompatible, "ftp://bad", DEFAULT_MODEL, Some("x")).is_err());
        assert_eq!(ErrorKind::Auth.as_str(), "authentication");
    }
}
