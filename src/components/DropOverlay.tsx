import { FileDown } from "lucide-react";
import { t } from "../lib/i18n";

export function DropOverlay({ comparing, many }: { comparing: boolean; many: boolean }) {
  return (
    <div className="fixed inset-0 z-40 flex items-center justify-center bg-bg/85 pointer-events-none">
      <div className="flex flex-col items-center gap-3 border border-dashed border-accent rounded-md px-16 py-12">
        <FileDown size={36} strokeWidth={1.5} className="text-accent" />
        <span className="label !text-text">{comparing ? t("Drop one or two PDFs to compare them") : many ? t("Drop PDFs to add them") : t("Drop PDFs, photos, Word, Excel or PowerPoint files to add them")}</span>
      </div>
    </div>
  );
}
