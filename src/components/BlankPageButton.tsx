// Adds an empty page after a page, or at the end.
import { FilePlus } from "lucide-react";
import { api } from "../lib/api";
import { useWorkspace } from "../lib/context";
import { t } from "../lib/i18n";
import { blankPlace } from "../lib/store";
import { Button, IconButton } from "./ui/controls";

export function BlankPageButton({ after, icon }: { after: string | null; icon?: boolean }) {
  const { state, dispatch, fail } = useWorkspace();
  const insert = async () => {
    const { at, width, height } = blankPlace(state, after);
    try {
      dispatch({ type: "insertBlank", source: await api.addBlankPage(width, height), at });
    } catch (e) {
      fail(e);
    }
  };
  const title = after ? t("Insert a blank page after this one") : t("Add a blank page at the end");
  if (icon)
    return (
      <IconButton label={title} className="shrink-0 !bg-transparent" onClick={insert}>
        <FilePlus size={13} strokeWidth={1.5} />
      </IconButton>
    );
  return (
    <Button size="sm" aria-label={title} title={title} onClick={insert}>
      <FilePlus size={12} strokeWidth={1.5} /> <span className="max-[1100px]:hidden">{t("Blank page")}</span>
    </Button>
  );
}
