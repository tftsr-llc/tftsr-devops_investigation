import React, { useState, useCallback, useEffect } from "react";
import { useNavigate, useParams } from "react-router-dom";
import { Upload, File, Trash2, ShieldCheck, AlertTriangle, Image as ImageIcon } from "lucide-react";
import { Button, Card, CardHeader, CardTitle, CardContent, Badge } from "@/components/ui";
import { PiiSpanList } from "@/components/PiiDiffViewer";
import {
  uploadLogFileCmd,
  deleteLogFileCmd,
  detectPiiCmd,
  applyRedactionsCmd,
  getIssueCmd,
  uploadImageAttachmentCmd,
  uploadPasteImageCmd,
  listImageAttachmentsCmd,
  deleteImageAttachmentCmd,
  type LogFile,
  type PiiSpan,
  type ImageAttachment,
} from "@/lib/tauriCommands";
import ImageGallery from "@/components/ImageGallery";
import { storeFile } from "@/lib/storeFile";
import { onFileDrop } from "@/lib/fileDrop";

const IMAGE_PATH = /\.(png|jpe?g|gif|bmp|webp|svg)$/i;
const baseName = (path: string) => path.split(/[\\/]/).pop() ?? path;

/** A chosen file, or one dropped on the desktop app, which arrives as a path. */
type Entry = { file: globalThis.File; path?: string; uploaded?: LogFile };

type Review = { spans: PiiSpan[]; approved: string[] };

export default function LogUpload() {
  const { id } = useParams<{ id: string }>();
  const navigate = useNavigate();
  const [files, setFiles] = useState<Entry[]>([]);
  const [images, setImages] = useState<ImageAttachment[]>([]);
  // PII found per log file id, and which of it will be redacted.
  const [reviews, setReviews] = useState<Record<string, Review>>({});
  const [saving, setSaving] = useState(0);
  const [isUploading, setIsUploading] = useState(false);
  const [isDetecting, setIsDetecting] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const handleDrop = useCallback(
    (e: React.DragEvent) => {
      e.preventDefault();
      const droppedFiles = Array.from(e.dataTransfer.files);
      setFiles((prev) => [...prev, ...droppedFiles.map((f) => ({ file: f }))]);
    },
    []
  );

  const reportFailures = (results: PromiseSettledResult<unknown>[], names: string[]) => {
    const failed = results.flatMap((r, i) =>
      r.status === "rejected" ? [`${names[i]}: ${String(r.reason)}`] : []
    );
    if (failed.length > 0) setError(failed.join("; "));
  };

  const handleFileSelect = (e: React.ChangeEvent<HTMLInputElement>) => {
    if (e.target.files) {
      const selected = Array.from(e.target.files);
      setFiles((prev) => [...prev, ...selected.map((f) => ({ file: f }))]);
    }
  };

  // An uploaded log is sent with the next message, so removing it deletes it.
  const removeFile = async (index: number) => {
    // Its id is not known until the upload finishes.
    if (isUploading) return;
    const uploaded = files[index]?.uploaded;
    try {
      if (uploaded) await deleteLogFileCmd(uploaded.id);
      setFiles((prev) => prev.filter((_, i) => i !== index));
    } catch (err) {
      setError(String(err));
    }
  };

  const handleUpload = async () => {
    if (!id || files.length === 0) return;
    setIsUploading(true);
    setError(null);
    try {
      // One failure must not lose track of the files that did upload: those are
      // sent with the next message, so they have to stay visible and removable.
      const results = await Promise.allSettled(
        files.map(async (entry) => {
          if (entry.uploaded) return entry;
          const logFile = await uploadLogFileCmd(id, entry.path ?? (await storeFile(entry.file)));
          return { ...entry, uploaded: logFile };
        })
      );
      // Merge into the list as it is now: it may have changed while uploading.
      const done = new Map(
        results.flatMap((r) => (r.status === "fulfilled" ? [[r.value.file, r.value] as const] : []))
      );
      setFiles((current) => current.map((entry) => done.get(entry.file) ?? entry));
      reportFailures(results, files.map((f) => f.file.name));
    } catch (err) {
      setError(String(err));
    } finally {
      setIsUploading(false);
    }
  };

  const saveRedactions = (logFileId: string, approved: string[]) => {
    setSaving((n) => n + 1);
    return applyRedactionsCmd(logFileId, approved).finally(() => setSaving((n) => n - 1));
  };

  const setReview = (logFileId: string, review: Review) =>
    setReviews((all) => ({ ...all, [logFileId]: review }));

  const isReviewed = (log: LogFile) => Boolean(reviews[log.id]) || log.redacted;

  // Every file is checked, and what is found is redacted until the user keeps it.
  // Checking again picks up newly enabled patterns and resets the switches.
  const handleDetectPii = async (again: boolean) => {
    const pending = files.flatMap((f) =>
      f.uploaded && (again || !isReviewed(f.uploaded)) ? [f.uploaded] : []
    );
    setIsDetecting(true);
    setError(null);
    const results = await Promise.allSettled(
      pending.map(async (log) => {
        const { detections } = await detectPiiCmd(log.id);
        const approved = detections.map((s) => s.id);
        await saveRedactions(log.id, approved);
        setReview(log.id, { spans: detections, approved });
      })
    );
    reportFailures(results, pending.map((log) => log.file_name));
    setIsDetecting(false);
  };

  const handleToggleSpan = async (logFileId: string, span: PiiSpan, redact: boolean) => {
    const before = reviews[logFileId];
    const approved = redact
      ? [...before.approved, span.id]
      : before.approved.filter((id) => id !== span.id);
    setError(null);
    setReview(logFileId, { ...before, approved });
    try {
      await saveRedactions(logFileId, approved);
    } catch (err) {
      setReview(logFileId, before);
      setError(`Could not save that choice: ${String(err)}`);
    }
  };

  const handleImagesUpload = useCallback(async (imageFiles: File[]) => {
    if (!id || imageFiles.length === 0) return;

    setIsUploading(true);
    setError(null);
    try {
      const results = await Promise.allSettled(
        imageFiles.map(async (file) => uploadImageAttachmentCmd(id, await storeFile(file)))
      );
      const uploaded = results.flatMap((r) => (r.status === "fulfilled" ? [r.value] : []));
      setImages((prev) => [...prev, ...uploaded]);
      reportFailures(results, imageFiles.map((f) => f.name));
    } catch (err) {
      setError(String(err));
    } finally {
      setIsUploading(false);
    }
  }, [id]);

  const handleImageDrop = useCallback(
    (e: React.DragEvent) => {
      e.preventDefault();
      const droppedFiles = Array.from(e.dataTransfer.files);
      const imageFiles = droppedFiles.filter((f) => f.type.startsWith("image/"));
      
      if (imageFiles.length > 0) {
        handleImagesUpload(imageFiles);
      }
    },
    [handleImagesUpload]
  );

  const handleImageFileSelect = (e: React.ChangeEvent<HTMLInputElement>) => {
    if (e.target.files) {
      const selected = Array.from(e.target.files).filter((f) => f.type.startsWith("image/"));
      if (selected.length > 0) {
        handleImagesUpload(selected);
      }
    }
  };

  // eslint-disable-next-line @typescript-eslint/no-unused-vars
  const handlePaste = useCallback(
    async (e: React.ClipboardEvent) => {
      void e.clipboardData?.items;
      const imageItems = Array.from(e.clipboardData?.items || []).filter((item: DataTransferItem) => item.type.startsWith("image/"));
      
      for (const item of imageItems) {
        const file = item.getAsFile();
        if (file) {
          const reader = new FileReader();
          reader.onload = async () => {
            const base64Data = reader.result as string;
            try {
              const result = await uploadPasteImageCmd(id || "", base64Data, file.type);
              setImages((prev) => [...prev, result]);
            } catch (err) {
              setError(String(err));
            }
          };
          reader.readAsDataURL(file);
        }
      }
    },
    [id]
  );

  const handleDeleteImage = async (image: ImageAttachment) => {
    try {
      await deleteImageAttachmentCmd(image.id);
      setImages((prev) => prev.filter((img) => img.id !== image.id));
    } catch (err) {
      setError(String(err));
    }
  };




  useEffect(() => {
    if (!id) return;
    const addDropped = async (paths: string[]) => {
      setError(null);
      const logs = paths.filter((p) => !IMAGE_PATH.test(p));
      setFiles((prev) => [
        ...prev,
        ...logs.map((path) => ({ file: new globalThis.File([], baseName(path)), path })),
      ]);
      const pictures = paths.filter((p) => IMAGE_PATH.test(p));
      const results = await Promise.allSettled(
        pictures.map((path) => uploadImageAttachmentCmd(id, path))
      );
      const uploaded = results.flatMap((r) => (r.status === "fulfilled" ? [r.value] : []));
      setImages((prev) => [...prev, ...uploaded]);
      const failed = results.flatMap((r, i) =>
        r.status === "rejected" ? [`${baseName(pictures[i])}: ${String(r.reason)}`] : []
      );
      if (failed.length > 0) setError(failed.join("; "));
    };

    let cancelled = false;
    let stop: (() => void) | undefined;
    onFileDrop(addDropped)
      .then((unlisten) => {
        if (cancelled) unlisten();
        else stop = unlisten;
      })
      .catch((e) => setError(`Drag and drop is unavailable: ${String(e)}`));
    return () => {
      cancelled = true;
      stop?.();
    };
  }, [id]);

  const allUploaded = files.length > 0 && files.every((f) => f.uploaded);
  const logsReviewed = files.every((f) => f.uploaded && isReviewed(f.uploaded));
  const readyForTriage =
    !isUploading && !isDetecting && saving === 0 && logsReviewed && (files.length > 0 || images.length > 0);

  useEffect(() => {
    const handleGlobalPaste = (e: ClipboardEvent) => {
      if (document.activeElement?.tagName === "INPUT" || 
          document.activeElement?.tagName === "TEXTAREA" ||
          (document.activeElement as HTMLElement)?.isContentEditable || false) {
        return;
      }
      
      const items = e.clipboardData?.items;
      const imageItems = items ? Array.from(items).filter((item: DataTransferItem) => item.type.startsWith("image/")) : [];
      
      for (const item of imageItems) {
        const file = item.getAsFile();
        if (file) {
          e.preventDefault();
          const reader = new FileReader();
          reader.onload = async () => {
            const base64Data = reader.result as string;
            try {
              const result = await uploadPasteImageCmd(id || "", base64Data, file.type);
              setImages((prev) => [...prev, result]);
            } catch (err) {
              setError(String(err));
            }
          };
          reader.readAsDataURL(file);
          break;
        }
      }
    };

    window.addEventListener("paste", handleGlobalPaste);
    return () => window.removeEventListener("paste", handleGlobalPaste);
  }, [id]);

  // Logs already on the issue stay listed, so their review can be revisited.
  useEffect(() => {
    if (!id) return;
    getIssueCmd(id)
      .then((detail) =>
        setFiles((added) => [
          ...detail.log_files
            .filter((log) => !added.some((f) => f.uploaded?.id === log.id))
            .map((log) => ({
              file: new globalThis.File([], log.file_name),
              uploaded: log,
            })),
          ...added,
        ])
      )
      .catch((e) => setError(String(e)));
  }, [id]);

  useEffect(() => {
    if (id) {
      listImageAttachmentsCmd(id).then(setImages).catch(setError);
    }
  }, [id]);

  return (
    <div className="p-6 space-y-6">
      <div>
        <h1 className="text-3xl font-bold">Upload Logs</h1>
        <p className="text-muted-foreground mt-1">
          Upload log files for PII detection and redaction before triage.
        </p>
      </div>

      {/* Drop zone */}
      <div
        onDragOver={(e) => e.preventDefault()}
        onDrop={handleDrop}
        className="border-2 border-dashed rounded-lg p-8 text-center hover:border-primary transition-colors cursor-pointer"
        onClick={() => document.getElementById("file-input")?.click()}
      >
        <Upload className="w-8 h-8 mx-auto text-muted-foreground mb-2" />
        <p className="text-sm text-muted-foreground">
          Drag and drop log files here, or click to browse
        </p>
        <input
          id="file-input"
          type="file"
          multiple
          className="hidden"
          onChange={handleFileSelect}
          accept=".log,.txt,.out,.err,.syslog,.journal,.yaml,.yml,.json,.toml,.xml,.ini,.cfg,.conf,.config,.env,.properties,.md,.markdown,.rst,.csv,.tsv,.ndjson,.jsonl,.sql,.sh,.bash,.zsh,.py,.js,.ts,.rb,.go,.rs,.java,.html,.htm,.css,.diff,.patch,.pdf,.docx,.doc,.rtf,.pcap,.pcapng,.cap"
        />
        <details className="mt-2 text-sm text-gray-500 dark:text-gray-400">
          <summary className="cursor-pointer hover:text-gray-700 dark:hover:text-gray-200">
            Supported formats
          </summary>
          <div className="mt-1 pl-3 space-y-1">
            <div><span className="font-medium">Logs &amp; text:</span> .log, .txt, .out, .err, .syslog, .journal</div>
            <div><span className="font-medium">Config &amp; markup:</span> .yaml, .yml, .json, .toml, .xml, .ini, .cfg, .conf, .env, .properties</div>
            <div><span className="font-medium">Documents:</span> .pdf, .docx, .doc, .md, .rst, .rtf</div>
            <div><span className="font-medium">Data:</span> .csv, .tsv, .ndjson, .jsonl, .sql</div>
            <div><span className="font-medium">Code &amp; scripts:</span> .sh, .bash, .zsh, .py, .js, .ts, .rb, .go, .rs, .java, .html, .css, .diff, .patch</div>
            <div><span className="font-medium">Network captures:</span> .pcap, .pcapng, .cap (requires tshark or tcpdump)</div>
            <p className="mt-1 italic">Binary formats (PDF, DOCX, PCAP) will have their text extracted automatically. XLSX/XLS files are NOT supported - export as CSV instead.</p>
          </div>
        </details>
      </div>

      {/* File list */}
      {files.length > 0 && (
        <Card>
          <CardHeader>
            <CardTitle className="text-lg">Files ({files.length})</CardTitle>
          </CardHeader>
          <CardContent className="space-y-2">
            {files.map((entry, idx) => (
              <div key={idx} className="flex items-center justify-between rounded-md border p-2">
                <div className="flex items-center gap-2">
                  <File className="w-4 h-4 text-muted-foreground" />
                  <span className="text-sm">{entry.file.name}</span>
                  {/* A dropped path has no size until it is uploaded. */}
                  {(!entry.path || entry.uploaded) && (
                    <span className="text-xs text-muted-foreground">
                      ({((entry.uploaded?.file_size ?? entry.file.size) / 1024).toFixed(1)} KB)
                    </span>
                  )}
                  {entry.uploaded && (
                    <Badge variant="outline">Uploaded</Badge>
                  )}
                </div>
                <button
                  onClick={() => removeFile(idx)}
                  className="text-muted-foreground hover:text-destructive"
                >
                  <Trash2 className="w-4 h-4" />
                </button>
              </div>
            ))}
            {!allUploaded && (
              <Button onClick={handleUpload} disabled={isUploading} className="mt-2">
                {isUploading ? "Uploading..." : "Upload Files"}
              </Button>
            )}
          </CardContent>
        </Card>
      )}

      {/* Image Upload */}
      {id && (
        <>
          <div>
            <h2 className="text-2xl font-semibold flex items-center gap-2">
              <ImageIcon className="w-6 h-6" />
              Image Attachments
            </h2>
            <p className="text-muted-foreground mt-1">
              Upload or paste screenshots and images.
            </p>
          </div>

          {/* Image drop zone */}
          <div
            onDragOver={(e) => e.preventDefault()}
            onDrop={handleImageDrop}
            className="border-2 border-dashed border-primary/30 rounded-lg p-8 text-center hover:border-primary transition-colors cursor-pointer bg-primary/5"
            onClick={() => document.getElementById("image-input")?.click()}
          >
            <Upload className="w-8 h-8 mx-auto text-primary mb-2" />
            <p className="text-sm text-muted-foreground">
              Drag and drop images here, or click to browse
            </p>
            <p className="text-xs text-muted-foreground mt-2">
              Supported: PNG, JPEG, GIF, WebP, SVG
            </p>
            <input
              id="image-input"
              type="file"
              accept="image/*"
              className="hidden"
              onChange={handleImageFileSelect}
            />
          </div>

          {/* Paste button */}
          <div className="flex items-center gap-2">
            <Button
              onClick={async (e) => {
                e.preventDefault();
                document.execCommand("paste");
              }}
              variant="secondary"
            >
              Paste from Clipboard
            </Button>
            <span className="text-xs text-muted-foreground">
              Use Ctrl+V / Cmd+V or the button above to paste images
            </span>
          </div>

          {/* PII warning for images */}
          <div className="bg-amber-50 border border-amber-200 rounded-md p-3 dark:bg-amber-900/20 dark:border-amber-700">
            <AlertTriangle className="w-5 h-5 text-amber-600 dark:text-amber-400 inline mr-2" />
            <span className="text-sm text-amber-800 dark:text-amber-300">
              ⚠️ PII cannot be automatically redacted from images. Use at your own risk.
            </span>
          </div>

          {/* Image Gallery */}
          {images.length > 0 && (
            <Card>
              <CardHeader>
                <CardTitle className="text-lg flex items-center gap-2">
                  <ImageIcon className="w-5 h-5" />
                  Attached Images ({images.length})
                </CardTitle>
              </CardHeader>
              <CardContent>
                <ImageGallery
                  images={images}
                  onDelete={handleDeleteImage}
                  showWarning={false}
                />
              </CardContent>
            </Card>
          )}
        </>
      )}

      {/* PII Detection */}
      {allUploaded && (
        <Card>
          <CardHeader>
            <CardTitle className="text-lg flex items-center gap-2">
              <ShieldCheck className="w-5 h-5" />
              PII Detection
            </CardTitle>
          </CardHeader>
          <CardContent className="space-y-4">
            {!logsReviewed && (
              <Button onClick={() => handleDetectPii(false)} disabled={isDetecting}>
                {isDetecting ? "Detecting PII..." : "Detect PII"}
              </Button>
            )}
            {logsReviewed && files.length > 0 && (
              <Button
                variant="outline"
                onClick={() => handleDetectPii(true)}
                disabled={isDetecting || saving > 0}
              >
                {isDetecting ? "Detecting PII..." : "Check again"}
              </Button>
            )}
            {files.map(({ uploaded }) => {
              const review = uploaded && reviews[uploaded.id];
              if (!review) return null;
              return (
                <section key={uploaded.id} aria-label={uploaded.file_name} className="space-y-2">
                  <h4 className="text-sm font-medium">
                    {uploaded.file_name} ({review.spans.length} found)
                  </h4>
                  <PiiSpanList
                    spans={review.spans}
                    approved={review.approved}
                    disabled={saving > 0 || isDetecting}
                    onToggle={(span, redact) => handleToggleSpan(uploaded.id, span, redact)}
                  />
                </section>
              );
            })}
          </CardContent>
        </Card>
      )}

      {/* Error */}
      {error && (
        <div className="text-sm text-destructive bg-destructive/10 rounded-md p-3">
          {error}
        </div>
      )}

      {/* Continue */}
      <Button
        onClick={() => navigate(`/issue/${id}/triage`)}
        disabled={!readyForTriage}
        className="w-full"
        size="lg"
      >
        Continue to Triage
      </Button>
    </div>
  );
}
