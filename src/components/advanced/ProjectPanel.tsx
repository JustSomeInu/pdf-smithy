import { open, save } from "@tauri-apps/plugin-dialog";
import { useWorkspace } from "../../lib/context";
import { t } from "../../lib/i18n";
import { Button, Chip, Panel } from "../ui/controls";

const FILTERS = [{ name: "PDF Smithy", extensions: ["pdfanvil"] }];

export function ProjectPanel() {
  const { state, unfinished: work, busy } = useWorkspace();
  const saveAs = async () => {
    const path = await save({ title: t("Save project"), defaultPath: state.outputPath.replace(/\.pdf$/i, "") + ".pdfanvil", filters: FILTERS });
    if (path) await work.save(path.toLowerCase().endsWith(".pdfanvil") ? path : `${path}.pdfanvil`);
  };
  return (
    <Panel title={t("Project")} defaultOpen={false}>
      <div className="flex flex-wrap gap-2">
        <Button size="sm" disabled={busy || !state.pages.length} onClick={saveAs}>
          {t("Save project…")}
        </Button>
        <OpenProject />
      </div>
      <p className="text-[11px] text-dim">
        {t("Notes which files you use and what you did to their pages, not the files themselves. Passwords, recognized text and text under redaction boxes are left out.")}
      </p>
      <Chip checked={work.keep} onChange={work.setKeep} title={t("Offers your last work again after the app was closed or crashed. Turning it off deletes what was noted.")}>
        {t("Remember unfinished work")}
      </Chip>
    </Panel>
  );
}

export function OpenProject() {
  const { unfinished: work, busy } = useWorkspace();
  const pick = async () => {
    const path = await open({ title: t("Open project"), filters: FILTERS });
    if (typeof path === "string") await work.open(path);
  };
  return (
    <Button size="sm" disabled={busy} onClick={pick}>
      {t("Open project…")}
    </Button>
  );
}
