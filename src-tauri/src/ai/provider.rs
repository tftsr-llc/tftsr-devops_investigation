// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

use async_trait::async_trait;

use crate::ai::{ChatResponse, Message, ProviderInfo, Tool};
use crate::state::ProviderConfig;

#[async_trait]
pub trait Provider: Send + Sync {
    fn name(&self) -> &str;
    fn info(&self) -> ProviderInfo;
    async fn chat(
        &self,
        messages: Vec<Message>,
        config: &ProviderConfig,
        tools: Option<Vec<Tool>>,
    ) -> anyhow::Result<ChatResponse>;

    /// Whether pictures sent with a message reach the model.
    async fn accepts_images(&self, _config: &ProviderConfig) -> bool {
        true
    }

    /// Whether `chat` passes tools on to the model.
    fn supports_tools(&self) -> bool {
        true
    }

    /// Dynamically fetch the list of models actually available to this
    /// provider configuration (e.g. via the provider's own `/models`
    /// discovery endpoint), using the user-supplied API key/URL.
    ///
    /// Default implementation returns an error indicating no dynamic
    /// discovery is supported; callers should fall back to a static list
    /// (`info().models`) or plain text entry. Providers with a real
    /// discovery endpoint (OpenAI-compatible, Anthropic, Gemini, Mistral)
    /// override this.
    async fn list_models(&self, _config: &ProviderConfig) -> anyhow::Result<Vec<String>> {
        anyhow::bail!(
            "Dynamic model discovery is not supported for provider '{}'",
            self.name()
        )
    }
}

pub fn create_provider(config: &ProviderConfig) -> Box<dyn Provider> {
    // Match on provider_type (the kind), falling back to name for legacy configs
    let kind = if config.provider_type.is_empty() {
        config.name.as_str()
    } else {
        config.provider_type.as_str()
    };
    match kind {
        "anthropic" => Box::new(crate::ai::anthropic::AnthropicProvider),
        "gemini" => Box::new(crate::ai::gemini::GeminiProvider),
        "mistral" => Box::new(crate::ai::mistral::MistralProvider),
        "ollama" => Box::new(crate::ai::ollama::OllamaProvider),
        "tiiny" => Box::new(crate::ai::tiiny::TiinyProvider),
        _ => Box::new(crate::ai::openai::OpenAiProvider), // default: OpenAI-compatible
    }
}
