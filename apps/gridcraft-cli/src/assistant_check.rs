//! `gridcraft-cli assistant-check [--json]`: verifies the Assistant provider settings and secret
//! store without sending a model request, and optionally probes an OpenAI-compatible endpoint when
//! an `opencode-go` API key is present in the environment. The key is never written to output or
//! logs.

use gridcraft_engine::assistant_config;
use serde_json::json;

use crate::args::AssistantCheckArgs;
use crate::error::CliError;
use crate::{Io, outln};

pub(crate) fn run(a: &AssistantCheckArgs, io: &mut Io) -> Result<(), CliError> {
    let smoke = assistant_config::smoke_check().map_err(CliError::Engine)?;
    let key =
        ["OPENCODE_GO_API_KEY", "OPENCODE_API_KEY"].into_iter().find_map(|name| std::env::var(name).ok().filter(|value| !value.trim().is_empty()));
    let base = std::env::var("OPENCODE_GO_BASE_URL")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| assistant_config::OPENAI_BASE_URL.to_string());
    let connectivity = match key {
        Some(key) => match assistant_config::connectivity_check(&base, assistant_config::DEFAULT_MODEL, &key) {
            Ok(models) => format!("ok ({models} models)"),
            Err(e) => format!("failed ({})", e.replace(key.trim(), "[redacted]")),
        },
        None => "skipped (no opencode-go key in environment)".to_string(),
    };
    if a.json {
        outln!(
            io,
            "{}",
            serde_json::to_string_pretty(&json!({
                "config": {
                    "openaiCompatibleReady": smoke.openai_ready,
                    "ollamaReady": smoke.ollama_ready,
                    "secretNotInConfig": smoke.secret_not_in_config,
                    "defaultModel": smoke.default_model,
                    "ollamaBaseUrl": smoke.ollama_base_url,
                    "secretStore": smoke.secret_store,
                },
                "connectivity": connectivity,
            }))
            .unwrap_or_default()
        );
    } else {
        outln!(io, "assistant config: ok (secret store: {}, default model: {})", smoke.secret_store, smoke.default_model);
        outln!(io, "openai-compatible: ready={} secret-in-config={}", smoke.openai_ready, !smoke.secret_not_in_config);
        outln!(io, "ollama: ready={} base={}", smoke.ollama_ready, smoke.ollama_base_url);
        outln!(io, "connectivity: {connectivity}");
    }
    Ok(())
}
