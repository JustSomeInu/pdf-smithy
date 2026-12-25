import { Download } from "lucide-react";
import { useEffect, useState } from "react";
import { api } from "../lib/api";
import { t } from "../lib/i18n";

/** A button that is only there when there is a newer version. */
export function UpdateNotice({ on }: { on: boolean }) {
  const [version, setVersion] = useState<string | null>(null);
  useEffect(() => {
    let current = true;
    setVersion(null);
    if (on)
      api.newerVersion().then(
        (v) => current && setVersion(v),
        () => {},
      );
    return () => {
      current = false;
    };
  }, [on]);
  if (!version) return null;
  const text = t("Version {version} is available", { version });
  return (
    <button type="button" className="shrink-0 h-8 px-2.5 rounded-xs border border-accent text-accent text-[12px] whitespace-nowrap" onClick={() => void api.openDownloadPage()} title={`${text}. ${t("Open the download page")}`} aria-label={text}>
      <Download size={14} strokeWidth={1.5} className="min-[1320px]:hidden" />
      <span className="max-[1320px]:hidden">{text}</span>
    </button>
  );
}
