// Saves pages as PNG or JPEG pictures, as they look in the finished PDF.
import { useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { Images, Send } from "lucide-react";
import { api, errorCode, type PictureOptions, type SendTarget } from "../../lib/api";
import { useWorkspace } from "../../lib/context";
import { basename, formatBytes } from "../../lib/format";
import { t, tn } from "../../lib/i18n";
import { tm } from "../../lib/messages";
import type { WorkPage } from "../../lib/store";
import { buildJob } from "../ActionFooter";
import { Button, Panel, Segmented, Slider } from "../ui/controls";

type Scope = "all" | "selected" | "page";

export function PagePicturesPanel({ page }: { page: WorkPage }) {
  const { state, toast, fail, finished, busy, setBusy, pdfium } = useWorkspace();
  const [scope, setScope] = useState<Scope>("all");
  const [format, setFormat] = useState<PictureOptions["format"]>("png");
  const [dpi, setDpi] = useState(150);
  const [quality, setQuality] = useState(90);
  const [targets, setTargets] = useState<SendTarget[]>([]);
  const chosen = scope === "page" ? [page] : scope === "all" ? state.pages : state.pages.filter((p) => state.selected.includes(p.id));

  const run = async () => {
    const folder = await open({ directory: true, title: t("Folder for the pictures") });
    if (typeof folder !== "string") return;
    setBusy(true);
    setTargets([]);
    try {
      const name = basename(state.outputPath || state.sources[chosen[0].sourceId]?.name || "").replace(/\.[^.]+$/, "");
      const r = await api.exportPictures(buildJob(state, false, null, state.pages), { folder, pages: chosen.map((p) => state.pages.indexOf(p)), name: name || "page", format, dpi, quality, grayscale: state.settings.grayscale });
      setBusy(false);
      finished("done");
      toast("ok", tn(r.outputs.length, "Saved one picture · {size}", "Saved {n} pictures · {size}", { size: formatBytes(r.outputBytes) }));
      for (const w of r.warnings) toast("info", tm(w));
      setTargets(await api.pictureTargets().catch(() => []));
    } catch (e) {
      setBusy(false);
      finished(errorCode(e) === "cancelled" ? "cancelled" : "failed");
      if (errorCode(e) === "cancelled") toast("info", t("Cancelled. Pictures that were already saved stay in the folder."));
      else fail(e);
    } finally {
      setBusy(false);
    }
  };

  const send = (to: SendTarget) => api.sendPictures(to.id).then(() => toast("ok", t("Sent to {name}", { name: to.name })), fail);

  return (
    <Panel title={t("Pages as pictures")} defaultOpen={false}>
      <div className="flex flex-col gap-1.5">
        <span className="label">{t("Pages")}</span>
        <Segmented<Scope>
          ariaLabel={t("Pages to save as pictures")}
          size="sm"
          value={scope}
          onChange={setScope}
          options={[
            { value: "all", label: t("All") },
            { value: "selected", label: t("Selected ({n})", { n: state.selected.length }) },
            { value: "page", label: t("This page") },
          ]}
        />
      </div>
      <div className="flex flex-col gap-1.5">
        <span className="label">{t("Format")}</span>
        <Segmented<PictureOptions["format"]>
          ariaLabel={t("Picture format")}
          size="sm"
          value={format}
          onChange={setFormat}
          options={[
            { value: "png", label: "PNG", note: t("exact") },
            { value: "jpeg", label: "JPEG", note: t("smaller") },
          ]}
        />
      </div>
      <Slider label={t("Resolution")} value={dpi} min={72} max={600} step={1} unit="DPI" onChange={setDpi} />
      {format === "jpeg" && <Slider label={t("JPEG quality")} value={quality} min={1} max={100} onChange={setQuality} />}
      <p className="text-[11px] text-dim">{t("Shows the pages as they will be exported: redacted, cropped, filled in and numbered.")}</p>
      <div className="flex flex-wrap gap-2">
        <Button size="sm" disabled={busy || !pdfium || !chosen.length} onClick={run}>
          <Images size={12} strokeWidth={1.5} /> {t("Save pictures…")}
        </Button>
        {targets.map((to) => (
          <Button key={to.id} size="sm" disabled={busy} title={t("Opens the saved pictures there")} onClick={() => send(to)}>
            <Send size={12} strokeWidth={1.5} /> {t("Send to {name}", { name: to.name })}
          </Button>
        ))}
      </div>
    </Panel>
  );
}
