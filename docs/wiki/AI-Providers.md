# AI Providers

TRCAA supports 6+ AI providers, including custom providers with flexible authentication and API formats. API keys are stored encrypted with AES-256-GCM.

## Provider Factory

`ai/provider.rs::create_provider(config)` dispatches on `config.name` to the matching implementation. Adding a provider requires implementing the `Provider` trait and adding a match arm.

```rust
pub trait Provider {
    async fn chat(&self, messages: Vec<Message>, config: &ProviderConfig) -> Result<ChatResponse>;
    fn name(&self) -> &str;
}
```

---

## Dynamic Model Discovery

**Status:** ✅ **Implemented**

The **Model** field in Settings → AI Providers is a live dropdown for
any provider with a real discovery endpoint, instead of free-text-only
entry.

| Provider | Discovery endpoint | Dropdown behavior |
|----------|--------------------|--------------------|
| OpenAI | `GET /models` | Live dropdown + "Custom model..." escape hatch |
| Azure OpenAI | ⚠️ **Not supported yet** — Azure's discovery endpoint needs `?api-version=` + an `api-key` header, a different shape than the generic OpenAI path this PR wires up | Falls back to free-text entry |
| Anthropic | `GET /v1/models` | Live dropdown + "Custom model..." |
| Google Gemini | `GET /v1beta/models` (filtered to `generateContent`-capable models) | Live dropdown + "Custom model..." |
| Mistral AI | `GET /v1/models` | Live dropdown + "Custom model..." |
| Custom (OpenAI-compatible format) | `GET /models` on the configured URL | Live dropdown + "Custom model..." |
| Custom REST / GenAI formats | None — no standard discovery contract | **Unchanged**: curated hardcoded dropdown + free-text fallback |
| Ollama | Local `/api/tags` | **Unchanged**: existing dedicated Ollama dropdown |
| Tiiny (Local device) | `GET /v1/models` on the verified device (loaded models only) | Models loaded on the device; load and unload them in Settings > Tiiny |

**Behavior:**
- The frontend calls `list_provider_models` (Tauri command) once an
  API key is present, either automatically (editing an existing
  provider) or via the **"Refresh models"** button (adding a new
  provider / after typing a new key).
- On success, the live model IDs populate a dropdown, sorted
  alphabetically, with a **"Custom model..."** option that reveals a
  free-text field for anything not in the list (previews, deprecated
  IDs, etc).
- On failure (no discovery endpoint for that provider/format, bad key,
  network error), the UI falls back to the original free-text `Model`
  input with a small inline note.
- **Custom REST's existing curated ~19-model dropdown is intentionally
  untouched** — it never calls the dynamic discovery endpoint, since
  Custom REST gateways have no standard `/models` contract.

**Backend:** `Provider::list_models()` on the `ai::provider::Provider`
trait (default: returns an error — "no discovery support"). Overridden
in `ai/openai.rs`, `ai/anthropic.rs`, `ai/gemini.rs`, and
`ai/mistral.rs`. Exposed via the `list_provider_models` Tauri command
in `commands/ai.rs`, wired to `listProviderModelsCmd()` in
`src/lib/tauriCommands.ts`.

---

## Supported Providers

### 1. OpenAI-Compatible

Covers: OpenAI, Azure OpenAI, LM Studio, vLLM, **LiteLLM (AWS Bedrock)**, and any OpenAI-API-compatible endpoint.

| Field | Value |
|-------|-------|
| `config.name` | `"openai"` |
| Default URL | `https://api.openai.com/v1/chat/completions` |
| Auth | `Authorization: Bearer <api_key>` |
| Max tokens | 4096 |

**Models:** `gpt-4o`, `gpt-4o-mini`, `gpt-4-turbo`

**Custom endpoint:** Set `config.base_url` to any OpenAI-compatible API:
- LM Studio: `http://localhost:1234/v1`
- **LiteLLM (AWS Bedrock):** `http://localhost:8000/v1` — See [LiteLLM + Bedrock Setup](LiteLLM-Bedrock-Setup) for full configuration guide

---

### 2. Anthropic Claude

| Field | Value |
|-------|-------|
| `config.name` | `"anthropic"` |
| URL | `https://api.anthropic.com/v1/messages` |
| Auth | `x-api-key: <api_key>` + `anthropic-version: 2023-06-01` |
| Max tokens | 4096 |

**Models:** `claude-sonnet-4-20250514`, `claude-haiku-4-20250414`, `claude-3-5-sonnet-20241022`

---

### 3. Google Gemini

| Field | Value |
|-------|-------|
| `config.name` | `"gemini"` |
| URL | `https://generativelanguage.googleapis.com/v1beta/models/{model}:generateContent` |
| Auth | `x-goog-api-key: <api_key>` header |
| Max tokens | 4096 |

**Models:** `gemini-2.0-flash`, `gemini-2.0-pro`, `gemini-1.5-pro`, `gemini-1.5-flash`

---

### 4. Mistral AI

| Field | Value |
|-------|-------|
| `config.name` | `"mistral"` |
| Default URL | `https://api.mistral.ai/v1/chat/completions` |
| Auth | `Authorization: Bearer *** |
| Max tokens | 4096 |

**Models:** `mistral-large-latest`, `mistral-medium-latest`, `mistral-small-latest`, `open-mistral-nemo`

Uses OpenAI-compatible request/response format.

---

### 5. Ollama (Local / Offline)

| Field | Value |
|-------|-------|
| `config.name` | `"ollama"` |
| Default URL | `http://localhost:11434` |
| Auth | None |
| Max tokens | No limit enforced |
| **Tool Calling** | ✅ **Fully Supported** (v1.0.7+) |
| Timeout | 180s (tool calling), 60s (regular chat) |
| Retry Logic | 3 attempts with 2s delay |

**Recommended Models (≥3B parameters):**

| Model | Size | Min RAM | Notes |
|-------|------|---------|-------|
| `llama3.2:3b` | 2.0 GB | 6 GB | Balanced performance |
| `phi3.5:3.8b` | 2.2 GB | 6 GB | Excellent reasoning |
| `llama3.1:8b` | 4.7 GB | 10 GB | **RECOMMENDED** - Strong IT analysis |
| `qwen2.5:14b` | 9.0 GB | 16 GB | Best for complex log analysis |
| `gemma2:9b` | 5.5 GB | 12 GB | Google's efficient model |

**⚠️ Important:** Models with <3B parameters (e.g., `llama3.2:1b`) cannot reliably follow tool calling instructions. They will describe tools instead of invoking them.

**Features:**
- ✅ **Function Calling Support** (v1.0.7): Executes shell commands, kubectl operations
- ✅ **Multi-turn Tool Conversations**: Preserves `tool_call_id` for correlation
- ✅ **Resilient Parsing**: Skips malformed tool calls with warnings
- ✅ **Connection Reliability** (v1.0.8): Health checks, retry logic, extended timeouts
- ✅ **Auto-Start**: Automatically starts Ollama service if not running
- ✅ **Fully Offline**: No internet required, complete privacy

**Custom URL:** Change the Ollama URL in Settings → AI Providers → Ollama (stored in `settingsStore.ollama_url`).

**Troubleshooting:**

| Error | Cause | Solution |
|-------|-------|----------|
| "Cannot connect to Ollama" | Service not running | Run `ollama serve` or check auto-start |
| Timeout after 60s (chat) / 180s (tool calling) | Model too slow / tool calling needs more time | Use a smaller model, reduce tool usage, or wait for the higher tool-calling timeout to elapse |
| Tool calls described but not executed | Model too small (<3B) | Use `llama3.2:3b` or larger |
| Model not loaded | First request loads model | Wait 5-10s for model to load into VRAM |

**Performance Tips:**
- Use quantized models (Q4_K_M or Q4_0) for faster responses
- Keep model loaded with `ollama run <model>` in background
- Monitor VRAM usage - models stay loaded for 5 minutes by default

---

## Tiiny (Local Device)

| Field | Value |
|-------|-------|
| `config.provider_type` | `"tiiny"` |
| Display name | `Tiiny (Local device)` |
| URL | `http://<device IPv4>`, set by Settings > Tiiny. Never a host name. |
| Endpoint | `POST /v1/chat/completions` |
| Auth | `Authorization: Bearer <api_key>`, key from `tiiny auth key` |
| Streaming | Not supported |
| Timeout | 180s (chat), 15s (model listing) |
| **Chat** | Free. No license entitlement needed. |
| **Tool Calling** | Requires the `AGENTIC` entitlement and a model that reports `Tool Use` |
| Models | Chat models loaded on the device (`openai/gpt-oss-20b` was verified) |

Tiiny is a separate device on the user's network, and the second free local-model
option beside Ollama. Setup, discovery, the address rules, and the limits are in
[Tiiny](Tiiny).

**Trust checks:** the provider never sends a request until the address passes the
address rules and the device checks. Those checks are: `device.json` on port `39218`
matches the confirmed device; an anonymous `/v1/models` returns `401` with
`reason: missing_token`; then the key is sent. A loopback or host-name address is
refused. Custom endpoint paths and auth headers are ignored for this provider.

**Behavior:**
- The model must be listed as loaded on the device. Otherwise no content is sent
  and the error is `<model> is not loaded. Load it under Settings > Tiiny.`
- `app_id: "trcaa"` is added to each request so usage shows in the device statistics.
- A `200` reply with an error `code` in its body is reported as a failure.

**Troubleshooting:** see [Tiiny > Troubleshooting](Tiiny#troubleshooting) and
[Troubleshooting > Tiiny device](Troubleshooting#tiiny-device).

---

## Attachments

An attachment is never shortened.

- Up to 24,000 bytes in total, the files go into the message whole.
- Larger files are read part by part, one request per part, and the question is answered from notes on every part. A part that cannot be read fails the whole message, so a partial reading never looks complete. Triage shows "Reading attachments: part N of M".
- With tool calling, the model can read any part again, as written, with `read_attachment`.
- Text is redacted according to your PII settings before it is sent. A file reviewed on Log Upload is sent as reviewed: what you chose to keep is not redacted again.
- A large log means many requests: a 1 MB file is about 44 parts. With a paid provider this costs accordingly.
- A reply that stops early (output limit, content filter, refusal) is not accepted as notes: the part is read again in smaller pieces, then fails. A cut-off final answer says so. A custom API that reports no stop reason cannot be checked.
- Rate limits, timeouts and server errors are retried up to three times.
- Anthropic, Gemini and Mistral are not offered `read_attachment`: for large files they answer from the notes only.
- PNG, JPEG, GIF and WebP images on an issue go with every message. **PII in a picture cannot be redacted.** SVG is read as text. BMP, the custom single-prompt API and Ollama models without vision cannot take pictures; the message says which images were left out.
- Images go with every message, including after you switch providers. If a provider refuses them, the message is sent without them and says so. A text-only model that silently ignores images cannot be detected.
- Logs added on Log Upload are picked up by the next chat message. Removing an attached file deletes it.
- For Ollama, TRCAA sets `num_ctx` to fit each request, because Ollama otherwise drops overflow silently.
- A packet capture or PDF page that cannot be read in full is refused or named, not left out.

---

## Domain System Prompts

Each triage conversation is pre-loaded with a domain-specific expert system prompt from `src/lib/domainPrompts.ts`.

| Domain | Key areas covered |
|--------|------------------|
| **Linux** | systemd, filesystem, memory, networking, kernel, performance |
| **Windows** | Event Viewer, Active Directory, IIS, Group Policy, clustering |
| **Network** | DNS, firewalls, load balancers, BGP/OSPF, Layer 2, VPN |
| **Kubernetes** | Pod failures, service mesh, ingress, storage, Helm |
| **Databases** | Connection pools, slow queries, indexes, replication, MongoDB/Redis |
| **Virtualization** | vMotion, storage (VMFS), HA, snapshots; KVM/QEMU |
| **Hardware** | RAID, SMART data, ECC memory errors, thermal, BIOS/firmware |
| **Observability** | Prometheus/Grafana, ELK/OpenSearch, tracing, SLO/SLI burn rates |
| **Forensic** | Evidence integrity, timelines, persistence, intrusion indicators (uses the `forensic-investigator` agent) |

The domain prompt is injected as the first `system` role message in every new conversation.

---

## 6. Custom Provider (Multiple API Formats)

**Status:** ✅ **Implemented** (v3.0.x)

Custom providers allow integration with non-OpenAI-compatible APIs. The application supports multiple API formats:

### Format: OpenAI Compatible (Default)

Standard OpenAI `/chat/completions` endpoint with Bearer authentication.

| Field | Default Value |
|-------|--------------|
| `api_format` | `"openai"` |
| `custom_endpoint_path` | `/chat/completions` |
| `custom_auth_header` | `Authorization` |
| `custom_auth_prefix` | `Bearer ` |

**Use cases:**
- Self-hosted LLMs with OpenAI-compatible APIs
- Custom proxy services
- Enterprise gateways

---

### Format: TFTSR GenAI

**TFTSR GenAI Gateway** — Enterprise AI gateway with model proxying and cost tracking.

| Field | Value |
|-------|-------|
| `config.provider_type` | `"custom"` |
| `config.api_format` | `"generic-genai"` |
| Status | ⚠️ **Limited compatibility** |

**Known Limitations:**
- ❌ **Tool calling not supported**: Gateway returns `503 Service Unavailable` with error `"Gemini Filter Triggered: UNEXPECTED_TOOL_CALL"`
- ❌ **Shell execution unavailable**: Cannot use `execute_shell_command` or other function calling features
- ✅ **Basic chat works**: Text-only conversations function correctly
- ✅ **Workaround parser included**: Attempts to extract tool calls from malformed responses (ChatGPT JSON in `msg` field, Claude XML wrapper)

**Recommendation**: Use **LiteLLM + AWS Bedrock** (see [LiteLLM Setup Guide](LiteLLM-Bedrock-Setup)) or **Ollama** for full tool calling support.

**Root Cause**: TFTSR GenAI gateway applies content filtering that blocks structured tool call responses before they reach the client. This is a gateway-level restriction that cannot be worked around from the client side.

**Configuration (if needed for text-only use):**
```
Name:             TFTSR GenAI
Type:             Custom
API Format:       TFTSR GenAI
API URL:          https://your-gateway/api/v2/chat
Model:            your-model-name
API Key:          (your API key)
User ID:          user@example.com (optional, for cost tracking)
```

---

### Format: Custom REST (Generic)

**Generic Enterprise AI Gateway** — For AI platforms that use a non-OpenAI request/response format with centralized cost tracking and model access.

| Field | Value |
|-------|-------|
| `config.provider_type` | `"custom"` |
| `config.api_format` | `"custom_rest"` |
| API URL | Your gateway's base URL |
| Auth Header | Your gateway's auth header name |
| Auth Prefix | `` (empty if no prefix needed) |
| Endpoint Path | `` (empty if URL already includes full path) |

**Request Format:**
```json
{
  "model": "model-name",
  "prompt": "User's latest message",
  "system": "Optional system prompt",
  "sessionId": "uuid-for-conversation-continuity",
  "userId": "user@example.com"
}
```

**Response Format:**
```json
{
  "status": true,
  "sessionId": "uuid",
  "msg": "AI response text",
  "initialPrompt": false
}
```

**Key Differences from OpenAI:**
- **Single prompt** instead of message array (server manages history via `sessionId`)
- **Response in `msg` field** instead of `choices[0].message.content`
- **Session-based** conversation continuity (no need to resend history)
- **Cost tracking** via `userId` field (optional)

**Configuration (Settings → AI Providers → Add Provider):**
```
Name:             Custom REST Gateway
Type:             Custom
API Format:       Custom REST
API URL:          https://your-gateway/api/v2/chat
Model:            your-model-name
API Key:          (your API key)
User ID:          user@example.com (optional, for cost tracking)
Endpoint Path:    (leave empty if URL includes full path)
Auth Header:      x-custom-api-key
Auth Prefix:      (leave empty if no prefix)
```

**Troubleshooting:**

| Error | Cause | Solution |
|-------|-------|----------|
| 403 Forbidden | Invalid API key or insufficient permissions | Verify key in your gateway portal, check model access |
| Missing `userId` field | Configuration not saved | Ensure UI shows User ID field when `api_format=custom_rest` |
| No conversation history | `sessionId` not persisted | Session ID stored in `ProviderConfig.session_id` — currently per-provider, not per-conversation |

**Implementation Details:**
- Backend: `src-tauri/src/ai/openai.rs::chat_custom_rest()`
- Schema: `src-tauri/src/state.rs::ProviderConfig` (added `user_id`, `api_format`, custom auth fields)
- Frontend: `src/pages/Settings/AIProviders.tsx` (conditional UI for Custom REST + model dropdown)

---

## Custom Provider Configuration Fields

All providers support the following optional configuration fields (v3.0.x+):

| Field | Type | Purpose | Default |
|-------|------|---------|---------|
| `custom_endpoint_path` | `Option<String>` | Override endpoint path | `/chat/completions` |
| `custom_auth_header` | `Option<String>` | Custom auth header name | `Authorization` |
| `custom_auth_prefix` | `Option<String>` | Prefix before API key | `Bearer ` |
| `api_format` | `Option<String>` | API format (`openai` or `custom_rest`) | `openai` |
| `session_id` | `Option<String>` | Session ID for stateful APIs | None |
| `user_id` | `Option<String>` | User ID for cost tracking (Custom REST gateways) | None |
| `supports_tool_calling` | `Option<bool>` | Enable function/tool calling | `true` for built-in providers, `false` for custom |

**Backward Compatibility:**
All fields are optional and default to OpenAI-compatible behavior. Existing provider configurations are unaffected.

---

## Tool Calling Auto-Detection

**Status:** ✅ **Implemented** (v1.0.9+)

TRCAA can automatically detect whether a custom AI provider supports tool calling (function calling) by sending a test tool call and analyzing the response.

### How It Works

1. Navigate to **Settings → AI Providers** → Add/Edit Custom Provider
2. Configure your provider (API URL, key, model)
3. Click **"Auto-Detect Tool Calling Support"** button
4. System sends a simple test tool call to the provider
5. Checkbox automatically enabled/disabled based on result
6. Success/warning message displayed

### Detection Criteria

| Scenario | Result | Explanation |
|----------|--------|-------------|
| Provider returns `tool_calls` array with test tool | ✅ Tool calling supported | Checkbox enabled automatically |
| Provider responds without tool_calls | ⚠️ Not supported | Checkbox disabled automatically |
| Gateway returns 503 / "tool" error | ⚠️ Blocked at gateway level | Checkbox disabled (e.g., TFTSR GenAI) |
| Connection/auth/timeout error | ❌ Error displayed | User must fix connection issue |

### Test Tool

The auto-detection sends this minimal tool:

```rust
{
  "name": "test_tool",
  "description": "A test tool that returns 'success'. Call this tool with no arguments.",
  "parameters": {
    "type": "object",
    "properties": {},
    "required": []
  }
}
```

### Known Limitations

- **TFTSR GenAI**: Gateway blocks tool calls with `503 UNEXPECTED_TOOL_CALL` before they reach the model. Auto-detect correctly identifies this as "not supported."
- **Small Models**: Models <3B parameters (e.g., `llama3.2:1b`) may respond but describe tools instead of calling them. Auto-detect may return `true` (model capability) but runtime behavior will fail.
- **Timeout**: Detection uses same timeout as regular chat (60-180s depending on provider). Slow providers may timeout during detection.

### Manual Override

You can always manually toggle the `supports_tool_calling` checkbox:
- ✅ Enable: For providers you know support tool calling
- ❌ Disable: For text-only chat without shell execution or integrations

---

## Adding a New Provider

1. Create `src-tauri/src/ai/{name}.rs` implementing the `Provider` trait
2. Add a match arm in `ai/provider.rs::create_provider()`
3. Add the model list in `commands/ai.rs::list_providers()`
4. If the provider has a real model-discovery API, override `Provider::list_models()` to query it — this automatically enables the live dropdown in Settings → AI Providers (see [Dynamic Model Discovery](#dynamic-model-discovery)). If there's no discovery endpoint, skip this step: the trait default returns an error and the UI falls back to free-text model entry.
5. Add the TypeScript type in `src/lib/tauriCommands.ts`
6. Add a UI entry in `src/pages/Settings/AIProviders.tsx`
