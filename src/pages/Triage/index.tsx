import { useEffect, useRef, useState } from "react";
import { useParams, useNavigate } from "react-router-dom";
import { CheckCircle, ChevronRight } from "lucide-react";
import { open } from "@tauri-apps/plugin-dialog";
import { ChatWindow } from "@/components/ChatWindow";
import { TriageProgress } from "@/components/TriageProgress";
import { useSessionStore } from "@/stores/sessionStore";
import { useSettingsStore } from "@/stores/settingsStore";
import {
  chatMessageCmd,
  getIssueCmd,
  getIssueMessagesCmd,
  uploadLogFileCmd,
  updateIssueCmd,
  addFiveWhyCmd,
  addTimelineEventCmd,
} from "@/lib/tauriCommands";
import { AttachmentProgress } from "@/components/AttachmentProgress";
import { getDomainPrompt, detectDomain, nextDomain } from "@/lib/domainPrompts";
import { parseWhyResponse } from "@/lib/whyProgress";
import type { TriageMessage } from "@/lib/tauriCommands";

const CLOSE_PATTERNS = [
  "close this issue",
  "please close",
  "mark as resolved",
  "mark resolved",
  "issue is fixed",
  "issue is resolved",
  "resolve this",
  "this is resolved",
];

function isCloseIntent(message: string): boolean {
  const lower = message.toLowerCase();
  return CLOSE_PATTERNS.some((p) => lower.includes(p));
}

type PendingFile = { name: string; logFileId: string };

export default function Triage() {
  const { id } = useParams<{ id: string }>();
  const navigate = useNavigate();
  const [isLoading, setIsLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [pendingFiles, setPendingFiles] = useState<PendingFile[]>([]);
  // Why levels already stored for this issue, so a level is saved once
  const savedWhyLevels = useRef<Set<number>>(new Set());
  const initialized = useRef(false);

  const { currentIssue, messages, currentWhyLevel, activeDomain, startSession, addMessage, updateMessageContent, setWhyLevel, setActiveDomain } =
    useSessionStore();
  const { getActiveProvider } = useSettingsStore();

  useEffect(() => {
    if (!id || initialized.current) return;
    initialized.current = true;

    Promise.all([getIssueCmd(id), getIssueMessagesCmd(id)])
      .then(([detail, pastMessages]) => {
        startSession(detail.issue);
        savedWhyLevels.current = new Set(detail.resolution_steps.map((r) => r.step_order));
        const reached = Math.max(0, ...detail.resolution_steps.map((r) => r.step_order));
        if (reached > 1) setWhyLevel(reached);
      setActiveDomain(detail.issue.category);

        if (pastMessages.length > 0) {
          // Restore conversation history from DB
          pastMessages.forEach((m, i) => {
            addMessage({
              id: `hist-${i}`,
              issue_id: id,
              role: m.role,
              content: m.content,
              why_level: 0,
              created_at: Date.now() - (pastMessages.length - i) * 1000,
            });
          });
        } else if (detail.resolution_steps.length === 0) {
          // Fresh issue — show welcome prompt
          addMessage({
            id: "welcome",
            issue_id: id,
            role: "assistant",
            content: `I'll guide you through a 5-Whys root cause analysis for: **"${detail.issue.title}"**\n\nDomain: **${detail.issue.category || "General"}**\n\nDescribe the symptoms you're observing — error messages, affected services, and when the issue started.`,
            why_level: 0,
            created_at: Date.now(),
          });
        }
      })
      .catch((e) => setError(String(e)));
  }, [id, addMessage, setActiveDomain, startSession, setWhyLevel]);

  const handleAttach = async () => {
    if (!id) return;
    try {
      const selected = await open({
        multiple: true,
        filters: [
          { name: "Log & Text Files", extensions: ["log", "txt", "json", "xml", "yaml", "yml", "csv", "out", "err"] },
          { name: "Images", extensions: ["png", "jpg", "jpeg", "gif", "bmp", "webp"] },
          { name: "All Files", extensions: ["*"] },
        ],
      });
      if (!selected) return;
      const paths = Array.isArray(selected) ? selected : [selected];
      const failed: string[] = [];
      for (const filePath of paths) {
        try {
          const logFile = await uploadLogFileCmd(id, filePath);
          setPendingFiles((prev) => [...prev, { name: logFile.file_name, logFileId: logFile.id }]);
        } catch (e) {
          failed.push(`${filePath.split(/[\\/]/).pop()}: ${String(e)}`);
        }
      }
      if (failed.length > 0) setError(`Attachment failed: ${failed.join("; ")}`);
    } catch (e) {
      setError(`Attachment failed: ${String(e)}`);
    }
  };

  const handleSend = async (message: string) => {
    if (!id) return;

    // Close intent: works regardless of whether issue is fully loaded in session.
    // Save the user's reason as a resolution step so the Resolution page is never empty.
    if (isCloseIntent(message) && pendingFiles.length === 0) {
      try {
        await addFiveWhyCmd(id, 1, "Resolution", message, "Self-resolved by user");
        await updateIssueCmd(id, { status: "resolved" });
        navigate("/");
      } catch (e) {
        setError(String(e));
      }
      return;
    }

    if (!currentIssue) return;

    const provider = getActiveProvider();
    if (!provider) {
      setError("No AI provider configured. Go to Settings > AI Providers.");
      return;
    }

    setIsLoading(true);
    setError(null);

    const sentFiles = pendingFiles;
    const fileNames = sentFiles.map((f) => f.name);
    const displayContent =
      pendingFiles.length > 0
        ? `${message}${message ? "\n" : ""}📎 ${fileNames.join(", ")}`
        : message;

    const userMsg: TriageMessage = {
      id: `user-${Date.now()}`,
      issue_id: id,
      role: "user",
      content: displayContent,
      why_level: currentWhyLevel,
      created_at: Date.now(),
    };
    addMessage(userMsg);
    const logFileIds = pendingFiles.map((f) => f.logFileId);
    setPendingFiles([]);

    try {
      // Detect domain from conversation messages
      const messageContents = messages.map((m) => m.content);
      const detectedDomain = detectDomain(messageContents);

      // Update active domain if it has changed
      const domain = nextDomain(activeDomain, detectedDomain);
      if (domain !== activeDomain) {
        setActiveDomain(domain);
      }

      // Use the active domain for the system prompt
      const systemPrompt = activeDomain ? getDomainPrompt(activeDomain) : undefined;
      // Backend auto-redacts PII in both message text and attachments before sending to AI.
      const response = await chatMessageCmd(id, message, logFileIds, provider, systemPrompt);

      // Update the user bubble with what was actually stored (may be auto-redacted).
      // Fall back to the original message if user_message is absent (older backend builds).
      const suffix = fileNames.length > 0 ? `\n📎 ${fileNames.join(", ")}` : "";
      updateMessageContent(userMsg.id, (response.user_message ?? message) + suffix);

      const assistantMsg: TriageMessage = {
        id: `asst-${Date.now()}`,
        issue_id: id,
        role: "assistant",
        content: response.content,
        why_level: currentWhyLevel,
        created_at: Date.now(),
      };
      addMessage(assistantMsg);

      const progress = parseWhyResponse(response.content, currentWhyLevel, message);
      const stepLevel = progress.stepLevel;
      // Save in order (awaited): a revised level makes the backend replace it and
      // discard the later steps, so the root-cause save must not race it.
      const saves: Array<() => Promise<unknown>> = [];
      if (progress.revised) savedWhyLevels.current = new Set([...savedWhyLevels.current].filter((n) => n < stepLevel));
      if (progress.question && stepLevel >= 1 && stepLevel <= 5 && !savedWhyLevels.current.has(stepLevel)) {
        savedWhyLevels.current.add(stepLevel);
        saves.push(() =>
          addFiveWhyCmd(id, stepLevel, progress.question as string, response.content, "").catch(() => {
            savedWhyLevels.current.delete(stepLevel);
          })
        );
      }
      // The conclusion is its own step (order 6) so the RCA can quote it in full.
      if (progress.rootCause && !savedWhyLevels.current.has(6)) {
        savedWhyLevels.current.add(6);
        saves.push(() =>
          addFiveWhyCmd(id, 6, "Root cause", response.content, "").catch(() => {
            savedWhyLevels.current.delete(6);
          })
        );
        saves.push(() =>
          addTimelineEventCmd(id, "root_cause_identified", "Root cause stated by the assistant").catch(() => {})
        );
      } else if (progress.level !== currentWhyLevel && progress.level <= 5) {
        const verb = progress.level > currentWhyLevel ? "advanced to" : "returned to";
        saves.push(() =>
          addTimelineEventCmd(id, "why_level_advanced", `Investigation ${verb} Why ${progress.level}`).catch(() => {})
        );
      }
      void (async () => {
        for (const run of saves) await run();
      })();
      if (progress.level !== currentWhyLevel) setWhyLevel(progress.level);
    } catch (e) {
      // Keep the files attached, so a retry is not sent without them.
      setPendingFiles((added) => [...sentFiles, ...added]);
      setError(String(e));
    } finally {
      setIsLoading(false);
    }
  };

  const canProceed = currentWhyLevel >= 5 || messages.some(
    (m) => m.role === "assistant" && m.content.toLowerCase().includes("root cause")
  );

  return (
    <div className="flex flex-col h-full" data-testid="triage-page">
      <div className="border-b px-6 py-3 flex items-center justify-between">
        <div>
          <h1 className="font-semibold">{currentIssue?.title ?? "Loading..."}</h1>
          <p className="text-sm text-muted-foreground">5-Whys Root Cause Analysis</p>
        </div>
        <button
          onClick={() => navigate(`/issue/${id}/resolution`)}
          disabled={!canProceed}
          className="flex items-center gap-2 px-4 py-2 bg-primary text-primary-foreground rounded-md text-sm disabled:opacity-50 hover:opacity-90"
        >
          <CheckCircle className="w-4 h-4" />
          Resolution Steps
          <ChevronRight className="w-4 h-4" />
        </button>
      </div>

      <div className="px-6 py-3 border-b">
        <TriageProgress currentLevel={Math.min(currentWhyLevel, 5)} />
      </div>

      {error && (
        <div className="mx-6 mt-3 p-3 bg-destructive/10 border border-destructive/20 rounded-md text-sm text-destructive">
          {error}
        </div>
      )}

      <AttachmentProgress issueId={id ?? ""} active={isLoading} />

      <div className="flex-1 overflow-hidden">
        <ChatWindow
          messages={messages}
          onSend={handleSend}
          isLoading={isLoading}
          placeholder="Describe the problem or answer the AI's question..."
          pendingFiles={pendingFiles}
          onAttach={handleAttach}
          onRemoveFile={(i) => setPendingFiles((prev) => prev.filter((_, idx) => idx !== i))}
        />
      </div>
    </div>
  );
}
