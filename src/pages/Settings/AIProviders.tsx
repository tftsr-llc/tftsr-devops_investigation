import React, { useState, useEffect } from "react";
import { Plus, Pencil, Trash2, CheckCircle, XCircle, Zap } from "lucide-react";
import { Link } from "react-router-dom";
import { InlineUpsell } from "@/components/InlineUpsell";
import { ENTITLEMENTS } from "@/lib/entitlements";
import { useEntitlement } from "@/hooks/useEntitlement";
import {
  Card,
  CardHeader,
  CardTitle,
  CardContent,
  Button,
  Input,
  Label,
  Badge,
  Select,
  SelectTrigger,
  SelectValue,
  SelectContent,
  SelectItem,
  Separator,
} from "@/components/ui";
import { useSettingsStore } from "@/stores/settingsStore";
import {
  testProviderConnectionCmd,
  detectToolCallingSupportCmd,
  saveAiProviderCmd,
  loadAiProvidersCmd,
  deleteAiProviderCmd,
  listOllamaModelsCmd,
  listProviderModelsCmd,
  type ProviderConfig,
  type OllamaModel,
} from "@/lib/tauriCommands";

export const CUSTOM_REST_MODELS = [
  "ChatGPT4o",
  "ChatGPT4o-mini",
  "ChatGPT-o3-mini",
  "Gemini-2_0-Flash-001",
  "Gemini-2_5-Flash",
  "Claude-Sonnet-3_7",
  "Openai-gpt-4_1-mini",
  "Openai-o4-mini",
  "Claude-Sonnet-4",
  "ChatGPT-o3-pro",
  "OpenAI-ChatGPT-4_1",
  "OpenAI-GPT-4_1-Nano",
  "ChatGPT-5",
  "VertexGemini",
  "ChatGPT-5_1",
  "ChatGPT-5_1-chat",
  "ChatGPT-5_2-Chat",
  "Gemini-3_Pro-Preview",
  "Gemini-3_1-flash-lite-preview",
] as const;

export const CUSTOM_MODEL_OPTION = "__custom_model__";
export const CUSTOM_REST_FORMAT = "custom_rest";

const emptyProvider: ProviderConfig = {
  name: "",
  provider_type: "openai",
  api_url: "",
  api_key: "",
  model: "",
  max_tokens: 4096,
  temperature: 0.7,
  custom_endpoint_path: undefined,
  custom_auth_header: undefined,
  custom_auth_prefix: undefined,
  api_format: undefined,
  session_id: undefined,
  user_id: undefined,
  supports_tool_calling: false,
};

export default function AIProviders() {
  const { entitled: agenticEntitled } = useEntitlement(ENTITLEMENTS.AGENTIC);
  const {
    ai_providers,
    active_provider,
    addProvider,
    updateProvider,
    removeProvider,
    setActiveProvider,
    setProviders,
  } = useSettingsStore();

  const [editIndex, setEditIndex] = useState<number | null>(null);
  const [isAdding, setIsAdding] = useState(false);
  const [form, setForm] = useState<ProviderConfig>({ ...emptyProvider });
  const [testResult, setTestResult] = useState<{ success: boolean; message: string } | null>(null);
  const [isTestingConnection, setIsTestingConnection] = useState(false);
  const [isDetectingToolCalling, setIsDetectingToolCalling] = useState(false);
  const [isCustomModel, setIsCustomModel] = useState(false);
  const [customModelInput, setCustomModelInput] = useState("");
  const [ollamaModels, setOllamaModels] = useState<OllamaModel[]>([]);
  const [dynamicModels, setDynamicModels] = useState<string[]>([]);
  const [isLoadingModels, setIsLoadingModels] = useState(false);
  const [modelLookupError, setModelLookupError] = useState<string | null>(null);

  // Load providers from database on mount
  // Note: Auto-testing of active provider is handled in App.tsx on startup
  useEffect(() => {
    const loadProviders = async () => {
      try {
        const providers = await loadAiProvidersCmd();
        setProviders(providers);
      } catch (err) {
        console.error("Failed to load AI providers:", err);
      }
    };
    loadProviders();
  }, [setProviders]);

  // Load Ollama models when form provider type changes to ollama
  useEffect(() => {
    if (form.provider_type === "ollama") {
      const loadOllamaModels = async () => {
        try {
          const models = await listOllamaModelsCmd();
          setOllamaModels(models);
        } catch (err) {
          console.error("Failed to load Ollama models:", err);
          setOllamaModels([]);
        }
      };
      loadOllamaModels();
    }
  }, [form.provider_type]);

  /**
   * Providers with a real, callable model-discovery endpoint (excluding
   * Ollama, which has its own dedicated flow above, and Custom REST, whose
   * curated hardcoded dropdown + text fallback is intentionally untouched).
   */
  const isDynamicLookupEligible = (config: ProviderConfig) => {
    if (config.provider_type === "ollama") return false;
    if (config.provider_type === "custom" && config.api_format === CUSTOM_REST_FORMAT) {
      return false;
    }
    return true;
  };

  const fetchDynamicModels = async (config: ProviderConfig) => {
    if (!isDynamicLookupEligible(config) || !config.api_key) {
      setDynamicModels([]);
      setModelLookupError(null);
      return;
    }
    // Clear the previous provider's model list immediately so a stale
    // dropdown isn't selectable while the new fetch is in flight.
    setDynamicModels([]);
    setIsLoadingModels(true);
    setModelLookupError(null);
    try {
      const models = await listProviderModelsCmd(config);
      setDynamicModels(models);
      // If the currently configured model isn't in the discovered list
      // (deprecated/fine-tuned/region-specific IDs), don't let the Select
      // silently fall back to the placeholder while a value is still saved
      // — surface it via the "Custom model..." free-text path instead.
      if (config.model && !models.includes(config.model)) {
        setIsCustomModel(true);
        setCustomModelInput(config.model);
      }
    } catch (err) {
      // No discovery endpoint for this provider/format, or the lookup
      // failed (bad key, network, etc) — fall back to free-text entry.
      console.error("Failed to list models dynamically:", err);
      setDynamicModels([]);
      setModelLookupError(String(err));
    } finally {
      setIsLoadingModels(false);
    }
  };

  // Auto-fetch the live model list whenever the provider type/format/URL
  // change, provided an API key is already present (e.g. editing an
  // existing provider). Does NOT fire on every keystroke of the API key —
  // use the "Refresh models" button for that after typing a new key.
  useEffect(() => {
    if (isAdding) {
      fetchDynamicModels(form);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [isAdding, form.provider_type, form.api_format, form.api_url]);

  const startAdd = () => {
    setForm({ ...emptyProvider });
    setEditIndex(null);
    setIsAdding(true);
    setTestResult(null);
    setIsCustomModel(false);
    setCustomModelInput("");
    setDynamicModels([]);
    setModelLookupError(null);
  };

  const startEdit = (index: number) => {
    const provider = ai_providers[index];
    const apiFormat = provider.api_format;
    const nextForm = { ...provider, api_format: apiFormat };

    setForm(nextForm);
    setEditIndex(index);
    setIsAdding(true);
    setTestResult(null);
    setDynamicModels([]);
    setModelLookupError(null);

    const isCustomRestProvider =
      nextForm.provider_type === "custom" && apiFormat === CUSTOM_REST_FORMAT;
    const knownModel = CUSTOM_REST_MODELS.includes(nextForm.model as (typeof CUSTOM_REST_MODELS)[number]);

    if (isCustomRestProvider && !knownModel) {
      setIsCustomModel(true);
      setCustomModelInput(nextForm.model);
    } else {
      setIsCustomModel(false);
      setCustomModelInput("");
    }
  };

  const handleSave = async () => {
    if (!form.name || !form.api_url || !form.model) return;

    try {
      // Save to database
      await saveAiProviderCmd(form);

      // Update local state
      if (editIndex != null) {
        updateProvider(editIndex, form);
      } else {
        addProvider(form);
      }

      setIsAdding(false);
      setEditIndex(null);
      setForm({ ...emptyProvider });
    } catch (err) {
      console.error("Failed to save provider:", err);
      setTestResult({ success: false, message: `Failed to save: ${err}` });
    }
  };

  const handleCancel = () => {
    setIsAdding(false);
    setEditIndex(null);
    setForm({ ...emptyProvider });
    setTestResult(null);
  };

  const handleRemove = async (index: number) => {
    const provider = ai_providers[index];
    try {
      await deleteAiProviderCmd(provider.name);
      removeProvider(index);
    } catch (err) {
      console.error("Failed to delete provider:", err);
    }
  };

  const handleTest = async () => {
    setIsTestingConnection(true);
    setTestResult(null);
    try {
      const response = await testProviderConnectionCmd(form);
      setTestResult({ success: true, message: `OK: ${response.content.slice(0, 100)}` });
    } catch (err) {
      setTestResult({ success: false, message: String(err) });
    } finally {
      setIsTestingConnection(false);
    }
  };

  const handleAutoDetectToolCalling = async () => {
    setIsDetectingToolCalling(true);
    setTestResult(null);
    try {
      const supportsTools = await detectToolCallingSupportCmd(form);
      // Use functional update to avoid stale closure
      setForm((prev) => ({ ...prev, supports_tool_calling: supportsTools }));
      setTestResult({
        success: supportsTools, // Align success with actual outcome
        message: supportsTools
          ? "✅ Tool calling supported! Checkbox enabled automatically."
          : "⚠️ Tool calling not supported. Checkbox disabled automatically.",
      });
    } catch (err) {
      setTestResult({ success: false, message: `Auto-detect failed: ${String(err)}` });
    } finally {
      setIsDetectingToolCalling(false);
    }
  };

  const maskApiKey = (key?: string) => {
    if (!key) return "Not set";
    if (key.length <= 8) return "****";
    return key.slice(0, 4) + "..." + key.slice(-4);
  };

  return (
    <div className="px-6 pt-8 pb-6 space-y-6">
      <div className="flex items-center justify-between">
        <div>
          <h1 className="text-3xl font-bold">AI Providers</h1>
          <p className="text-muted-foreground mt-1">
            Configure AI model providers for triage and document generation.
          </p>
        </div>
        {!isAdding && (
          <Button onClick={startAdd}>
            <Plus className="w-4 h-4 mr-2" />
            Add Provider
          </Button>
        )}
      </div>

      {/* Provider list */}
      {ai_providers.length === 0 && !isAdding && (
        <Card>
          <CardContent className="p-8 text-center">
            <p className="text-muted-foreground">No providers configured yet.</p>
            <Button className="mt-3" onClick={startAdd}>
              <Plus className="w-4 h-4 mr-2" />
              Add your first provider
            </Button>
          </CardContent>
        </Card>
      )}

      {ai_providers.map((provider, idx) => (
        <Card key={`${provider.name}-${idx}`}>
          <CardContent className="p-4">
            <div className="flex items-center justify-between">
              <div className="space-y-1">
                <div className="flex items-center gap-2">
                  <span className="text-sm font-medium">{provider.name}</span>
                  <Badge variant="secondary">{provider.provider_type}</Badge>
                  {active_provider === provider.name && (
                    <Badge variant="success">Active</Badge>
                  )}
                </div>
                <p className="text-xs text-muted-foreground">
                  {provider.api_url} | Model: {provider.model} | Key: {maskApiKey(provider.api_key)}
                </p>
              </div>
              <div className="flex items-center gap-1">
                {active_provider !== provider.name && (
                  <Button
                    variant="ghost"
                    size="sm"
                    onClick={() => setActiveProvider(provider.name)}
                  >
                    <Zap className="w-3 h-3 mr-1" />
                    Set Active
                  </Button>
                )}
                <Button
                  variant="ghost"
                  size="sm"
                  aria-label="Edit provider"
                  onClick={() => startEdit(idx)}
                >
                  <Pencil className="w-3 h-3" />
                </Button>
                <Button
                  variant="ghost"
                  size="sm"
                  aria-label="Remove provider"
                  onClick={() => handleRemove(idx)}
                >
                  <Trash2 className="w-3 h-3 text-destructive" />
                </Button>
              </div>
            </div>
          </CardContent>
        </Card>
      ))}

      {/* Add/Edit form */}
      {isAdding && (
        <Card>
          <CardHeader>
            <CardTitle className="text-lg">
              {editIndex != null ? "Edit Provider" : "Add Provider"}
            </CardTitle>
          </CardHeader>
          <CardContent className="space-y-4">
            {form.provider_type !== "ollama" && form.provider_type !== "tiiny" && (
              <InlineUpsell code={ENTITLEMENTS.CLOUD_AI} />
            )}
            <div className="grid grid-cols-2 gap-4">
              <div className="space-y-2">
                <Label>Name</Label>
                <Input
                  value={form.name}
                  onChange={(e) => setForm({ ...form, name: e.target.value })}
                  placeholder="My OpenAI"
                />
              </div>
              <div className="space-y-2">
                <Label>Type</Label>
                <Select
                  value={form.provider_type}
                  onValueChange={(v) => {
                    const type = v as ProviderConfig["provider_type"];
                    const defaults: Partial<ProviderConfig> =
                      type === "ollama"
                        ? { api_url: "http://localhost:11434", api_key: "", model: "llama3.2:3b", supports_tool_calling: true }
                        : type === "openai"
                        ? { api_url: "https://api.openai.com/v1", supports_tool_calling: true }
                        : type === "anthropic"
                        ? { api_url: "https://api.anthropic.com", supports_tool_calling: true }
                        : type === "gemini"
                        ? { api_url: "https://generativelanguage.googleapis.com", supports_tool_calling: false }
                        : type === "mistral"
                        ? { api_url: "https://api.mistral.ai/v1", supports_tool_calling: true }
                        : type === "azure"
                        ? { supports_tool_calling: true }
                        : { supports_tool_calling: false }; // Custom providers default to false
                    setForm({ ...form, provider_type: type, model: "", ...defaults });
                    // Reset the custom-model escape hatch so switching type
                    // doesn't leave stale free-text visible while form.model
                    // is now "" (which would make handleSave silently no-op).
                    setIsCustomModel(false);
                    setCustomModelInput("");
                  }}
                >
                  <SelectTrigger>
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    <SelectItem value="openai">OpenAI</SelectItem>
                    <SelectItem value="anthropic">Anthropic</SelectItem>
                    <SelectItem value="gemini">Google Gemini</SelectItem>
                    <SelectItem value="mistral">Mistral AI</SelectItem>
                    <SelectItem value="ollama">Ollama</SelectItem>
                    <SelectItem value="tiiny">Tiiny</SelectItem>
                    <SelectItem value="azure">Azure OpenAI</SelectItem>
                    <SelectItem value="custom">Custom</SelectItem>
                  </SelectContent>
                </Select>
              </div>
            </div>
            {form.provider_type === "tiiny" ? (
              <div className="space-y-3">
                <p className="text-sm text-muted-foreground">
                  A Tiiny is set up and verified on its own page:{" "}
                  <Link to="/settings/tiiny" className="underline">
                    Settings &gt; Tiiny
                  </Link>
                  .
                </p>
                <Button variant="ghost" onClick={handleCancel}>
                  Cancel
                </Button>
              </div>
            ) : (
              <>
            <div className="space-y-2">
              <Label>API URL</Label>
              <Input
                value={form.api_url}
                onChange={(e) => setForm({ ...form, api_url: e.target.value })}
                placeholder="https://api.openai.com/v1"
              />
            </div>
            <div className="grid grid-cols-2 gap-4">
              <div className="space-y-2">
                <Label>API Key</Label>
                <Input
                  type="password"
                  value={form.api_key ?? ""}
                  onChange={(e) => setForm({ ...form, api_key: e.target.value })}
                  placeholder="sk-..."
                />
              </div>
              {!(form.provider_type === "custom" && form.api_format === CUSTOM_REST_FORMAT) && (
                <div className="space-y-2">
                  <div className="flex items-center justify-between">
                    <Label>Model</Label>
                    {isDynamicLookupEligible(form) && (
                      <Button
                        type="button"
                        variant="ghost"
                        size="sm"
                        className="h-6 px-2 text-xs"
                        disabled={isLoadingModels || !form.api_key}
                        onClick={() => fetchDynamicModels(form)}
                      >
                        {isLoadingModels ? "Loading..." : "Refresh models"}
                      </Button>
                    )}
                  </div>
                  {form.provider_type === "ollama" ? (
                    <Select
                      value={form.model}
                      onValueChange={(v) => setForm({ ...form, model: v })}
                    >
                      <SelectTrigger>
                        <SelectValue placeholder="Select installed model..." />
                      </SelectTrigger>
                      <SelectContent>
                        {ollamaModels.length > 0 ? (
                          ollamaModels.map((model) => (
                            <SelectItem key={model.name} value={model.name}>
                              {model.name}
                            </SelectItem>
                          ))
                        ) : (
                          <div className="px-2 py-1.5 text-sm text-muted-foreground">
                            No models installed. Go to Settings → Ollama to pull models.
                          </div>
                        )}
                      </SelectContent>
                    </Select>
                  ) : isDynamicLookupEligible(form) && dynamicModels.length > 0 ? (
                    <>
                      <Select
                        value={isCustomModel ? CUSTOM_MODEL_OPTION : form.model}
                        onValueChange={(value) => {
                          if (value === CUSTOM_MODEL_OPTION) {
                            setIsCustomModel(true);
                            setCustomModelInput(form.model);
                          } else {
                            setIsCustomModel(false);
                            setCustomModelInput("");
                            setForm({ ...form, model: value });
                          }
                        }}
                      >
                        <SelectTrigger>
                          <SelectValue placeholder="Select a model..." />
                        </SelectTrigger>
                        <SelectContent>
                          {dynamicModels.map((model) => (
                            <SelectItem key={model} value={model}>
                              {model}
                            </SelectItem>
                          ))}
                          <SelectItem value={CUSTOM_MODEL_OPTION}>Custom model...</SelectItem>
                        </SelectContent>
                      </Select>
                      {isCustomModel && (
                        <Input
                          value={customModelInput}
                          onChange={(e) => {
                            const value = e.target.value;
                            setCustomModelInput(value);
                            setForm({ ...form, model: value });
                          }}
                          placeholder="Enter custom model ID"
                        />
                      )}
                    </>
                  ) : (
                    <>
                      <Input
                        value={form.model}
                        onChange={(e) => setForm({ ...form, model: e.target.value })}
                        placeholder="gpt-4o"
                      />
                      {isDynamicLookupEligible(form) && modelLookupError && (
                        <p className="text-xs text-muted-foreground">
                          Live model list unavailable ({form.api_key ? "check API key/URL" : "enter an API key"}) — using free text entry.
                        </p>
                      )}
                    </>
                  )}
                </div>
              )}
            </div>
            <div className="grid grid-cols-2 gap-4">
              <div className="space-y-2">
                <Label>Max Tokens</Label>
                <Input
                  type="number"
                  value={form.max_tokens ?? 4096}
                  onChange={(e) => setForm({ ...form, max_tokens: Number(e.target.value) })}
                />
              </div>
              <div className="space-y-2">
                <Label>Temperature</Label>
                <Input
                  type="number"
                  step="0.1"
                  min="0"
                  max="2"
                  value={form.temperature ?? 0.7}
                  onChange={(e) => setForm({ ...form, temperature: Number(e.target.value) })}
                />
              </div>
            </div>

            {/* Custom provider format options */}
            {form.provider_type === "custom" && (
              <>
                <Separator />
                <div className="space-y-4">
                  <div className="space-y-2">
                    <Label>API Format</Label>
                    <Select
                      value={form.api_format ?? "openai"}
                      onValueChange={(v) => {
                        const format = v;
                        const defaults =
                          format === CUSTOM_REST_FORMAT
                            ? {
                                custom_endpoint_path: "",
                                custom_auth_header: "",
                                custom_auth_prefix: "",
                              }
                            : {
                                custom_endpoint_path: "/chat/completions",
                                custom_auth_header: "Authorization",
                                custom_auth_prefix: "Bearer ",
                              };
                        setForm({ ...form, api_format: format, ...defaults });
                        if (format !== CUSTOM_REST_FORMAT) {
                          setIsCustomModel(false);
                          setCustomModelInput("");
                        }
                      }}
                    >
                      <SelectTrigger>
                        <SelectValue />
                      </SelectTrigger>
                      <SelectContent>
                        <SelectItem value="openai">OpenAI Compatible</SelectItem>
                        <SelectItem value={CUSTOM_REST_FORMAT}>Custom REST</SelectItem>
                      </SelectContent>
                    </Select>
                    <p className="text-xs text-muted-foreground">
                      Select the API format. Custom REST uses a non-OpenAI request/response structure.
                    </p>
                  </div>

                  <div className="grid grid-cols-2 gap-4">
                    <div className="space-y-2">
                      <Label>Endpoint Path</Label>
                      <Input
                        value={form.custom_endpoint_path ?? ""}
                        onChange={(e) =>
                          setForm({ ...form, custom_endpoint_path: e.target.value })
                        }
                        placeholder="/chat/completions"
                      />
                      <p className="text-xs text-muted-foreground">
                        Path appended to API URL. Leave empty if URL includes full path.
                      </p>
                    </div>
                    <div className="space-y-2">
                      <Label>Auth Header Name</Label>
                      <Input
                        value={form.custom_auth_header ?? ""}
                        onChange={(e) =>
                          setForm({ ...form, custom_auth_header: e.target.value })
                        }
                        placeholder="Authorization"
                      />
                      <p className="text-xs text-muted-foreground">
                        Header name for authentication (e.g., "Authorization" or "x-api-key")
                      </p>
                    </div>
                  </div>

                  <div className="space-y-2">
                    <Label>Auth Prefix</Label>
                    <Input
                      value={form.custom_auth_prefix ?? ""}
                      onChange={(e) => setForm({ ...form, custom_auth_prefix: e.target.value })}
                      placeholder="Bearer "
                    />
                    <p className="text-xs text-muted-foreground">
                      Prefix added before API key (e.g., "Bearer " for OpenAI, empty for Custom REST)
                    </p>
                  </div>

                  {/* Custom REST specific: User ID field */}
                  {form.api_format === CUSTOM_REST_FORMAT && (
                    <div className="space-y-2">
                      <Label>Email Address</Label>
                      <Input
                        value={form.user_id ?? ""}
                        onChange={(e) => setForm({ ...form, user_id: e.target.value })}
                        placeholder="user@example.com"
                      />
                      <p className="text-xs text-muted-foreground">
                        Optional: Email address for usage tracking. If omitted, costs are attributed to the API key owner.
                      </p>
                    </div>
                  )}

                  {/* Custom REST specific: model dropdown with custom option */}
                  {form.api_format === CUSTOM_REST_FORMAT && (
                    <div className="space-y-2">
                      <Label>Model</Label>
                      <Select
                        value={isCustomModel ? CUSTOM_MODEL_OPTION : form.model}
                        onValueChange={(value) => {
                          if (value === CUSTOM_MODEL_OPTION) {
                            setIsCustomModel(true);
                            if (CUSTOM_REST_MODELS.includes(form.model as (typeof CUSTOM_REST_MODELS)[number])) {
                              setForm({ ...form, model: "" });
                              setCustomModelInput("");
                            }
                          } else {
                            setIsCustomModel(false);
                            setCustomModelInput("");
                            setForm({ ...form, model: value });
                          }
                        }}
                      >
                        <SelectTrigger>
                          <SelectValue placeholder="Select a model..." />
                        </SelectTrigger>
                        <SelectContent>
                          {CUSTOM_REST_MODELS.map((model) => (
                            <SelectItem key={model} value={model}>
                              {model}
                            </SelectItem>
                          ))}
                          <SelectItem value={CUSTOM_MODEL_OPTION}>Custom model...</SelectItem>
                        </SelectContent>
                      </Select>
                      {isCustomModel && (
                        <Input
                          value={customModelInput}
                          onChange={(e) => {
                            const value = e.target.value;
                            setCustomModelInput(value);
                            setForm({ ...form, model: value });
                          }}
                          placeholder="Enter custom model ID"
                        />
                      )}
                    </div>
                  )}

                  {/* Tool Calling Support Toggle — agentic is a paid feature */}
                  <div className="space-y-2 pt-4 border-t">
                    {!agenticEntitled && <InlineUpsell code={ENTITLEMENTS.AGENTIC} />}
                    <div className="flex items-center justify-between">
                      <div className="space-y-0.5">
                        <Label htmlFor="supports-tool-calling" className="text-base">Tool Calling Support</Label>
                        <p className="text-xs text-muted-foreground">
                          Enable if this provider supports function/tool calling for shell execution and integrations
                        </p>
                      </div>
                      <input
                        id="supports-tool-calling"
                        type="checkbox"
                        checked={form.supports_tool_calling ?? false}
                        disabled={!agenticEntitled}
                        onChange={(e) =>
                          setForm({ ...form, supports_tool_calling: e.target.checked })
                        }
                        className="h-5 w-5 rounded border-gray-300 text-primary focus:ring-primary cursor-pointer disabled:cursor-not-allowed disabled:opacity-50"
                      />
                    </div>
                    <Button
                      variant="outline"
                      size="sm"
                      onClick={handleAutoDetectToolCalling}
                      disabled={isTestingConnection || isDetectingToolCalling || !agenticEntitled}
                      className="w-full"
                    >
                      <Zap className="w-4 h-4 mr-2" />
                      {isDetectingToolCalling ? "Detecting..." : "Auto-Detect Tool Calling Support"}
                    </Button>
                  </div>
                </div>
              </>
            )}

            {/* Test result */}
            {testResult && (
              <div
                className={`flex items-center gap-2 rounded-md p-3 text-sm ${
                  testResult.success
                    ? "bg-green-50 dark:bg-green-950 text-green-700 dark:text-green-300"
                    : "bg-destructive/10 text-destructive"
                }`}
              >
                {testResult.success ? (
                  <CheckCircle className="w-4 h-4" />
                ) : (
                  <XCircle className="w-4 h-4" />
                )}
                {testResult.message}
              </div>
            )}

            <Separator />

            <div className="flex items-center gap-2">
              <Button onClick={handleSave}>Save</Button>
              <Button variant="outline" onClick={handleTest} disabled={isTestingConnection || isDetectingToolCalling}>
                {isTestingConnection ? "Testing..." : "Test Connection"}
              </Button>
              <Button variant="ghost" onClick={handleCancel}>
                Cancel
              </Button>
            </div>
              </>
            )}
          </CardContent>
        </Card>
      )}
    </div>
  );
}
