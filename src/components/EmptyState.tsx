import type { ReactNode } from "react";
import { FilePlus2, Files } from "lucide-react";
import { useWorkspace } from "../lib/context";
import { t } from "../lib/i18n";
import { pickFiles } from "./Toolbar";
import { Button } from "./ui/controls";

export function EmptyState({ children }: { children?: ReactNode }) {
  const { openPaths, openMany, busy } = useWorkspace();
  return (
    <div className="h-full flex items-center justify-center p-8">
      <div className="flex flex-col items-center gap-4 border border-dashed border-line-strong rounded-md px-20 py-14 text-center">
        <span className="text-accent font-mono text-3xl leading-none">▮</span>
        <div className="label !text-text">{t("Nothing open yet")}</div>
        <p className="text-muted text-[12px] max-w-[340px]">
          {t("Drop PDFs, photos, Word, Excel or PowerPoint files anywhere in this window to merge, sort, shrink or redact them. Everything stays on this computer.")}
        </p>
        <Button variant="primary" onClick={async () => openPaths(await pickFiles())}>
          <FilePlus2 size={14} strokeWidth={1.5} /> {t("Add files")}
        </Button>
        <Button size="sm" variant="ghost" disabled={busy} onClick={openMany} title={t("The same steps for several PDFs, each saved as its own file")}>
          <Files size={13} strokeWidth={1.5} /> {t("Many files…")}
        </Button>
        {children}
      </div>
    </div>
  );
}
