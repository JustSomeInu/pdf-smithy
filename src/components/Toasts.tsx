import { useState } from "react";
import { X } from "lucide-react";
import { t } from "../lib/i18n";
import type { Toast } from "../lib/context";
import { cx } from "./ui/controls";

async function copy(text: string): Promise<void> {
  try {
    await navigator.clipboard.writeText(text);
  } catch {
    const area = Object.assign(document.createElement("textarea"), { value: text });
    document.body.append(area);
    area.select();
    document.execCommand("copy");
    area.remove();
  }
}

function CopyReport({ report }: { report: string }) {
  const [copied, setCopied] = useState(false);
  return (
    <button
      className="self-start text-[11px] text-muted underline underline-offset-2 hover:text-text"
      title={t("Copies what went wrong, the app version and the system. File names are left out, nothing is sent.")}
      onClick={() => void copy(report).then(() => setCopied(true))}
    >
      {copied ? t("Copied") : t("Copy error report")}
    </button>
  );
}

export function Toasts({ toasts, dismiss }: { toasts: Toast[]; dismiss: (id: number) => void }) {
  return (
    <div className="fixed right-5 bottom-24 z-50 flex flex-col gap-2 max-w-[460px]">
      {toasts.map((toast) => (
        <div
          key={toast.id}
          role="status"
          className={cx(
            "flex items-start gap-3 bg-panel border border-line-strong border-l-2 rounded-xs px-3.5 py-2.5 num text-[12px] leading-relaxed",
            toast.kind === "ok" && "border-l-ok",
            toast.kind === "error" && "border-l-err",
            toast.kind === "info" && "border-l-warn",
          )}
        >
          <span className="flex-1 min-w-0 flex flex-col gap-1.5">
            <span className="break-words select-text">{toast.message}</span>
            {toast.report && <CopyReport report={toast.report} />}
          </span>
          <button className="text-muted hover:text-text" aria-label={t("Dismiss")} onClick={() => dismiss(toast.id)}>
            <X size={14} strokeWidth={1.5} />
          </button>
        </div>
      ))}
    </div>
  );
}
