// The offer to restore unfinished work, and the question about files that cannot be used.
import { useState } from "react";
import { History } from "lucide-react";
import type { FileProblem } from "../lib/api";
import { language, msg, t, tn } from "../lib/i18n";
import type { Unfinished } from "../lib/unfinished";
import { Button } from "./ui/controls";

export function RestoreBar({ work }: { work: Unfinished }) {
  if (!work.offer) return null;
  const { savedAt, pages, files } = work.offer;
  const when = new Date(savedAt * 1000).toLocaleString(language(), { dateStyle: "medium", timeStyle: "short" });
  return (
    <div role="region" aria-label={t("Unfinished work")} className="flex items-center gap-3 px-4 h-11 border-b border-line bg-panel text-[12px]">
      <History size={14} strokeWidth={1.5} className="text-accent shrink-0" />
      <span className="truncate">
        {t("You did not finish last time")}
        <span className="num text-[11px] text-muted">
          {" "}
          · {when} · {tn(pages, "1 page", "{n} pages")}, {tn(files, "1 file", "{n} files")}
        </span>
      </span>
      <Button size="sm" variant="primary" className="ml-auto" onClick={() => void work.open(null)}>
        {t("Restore unfinished work")}
      </Button>
      <Button size="sm" variant="ghost" onClick={work.discard}>
        {t("Discard")}
      </Button>
    </div>
  );
}

const REASONS: Record<FileProblem["reason"], string> = {
  missing: msg("not found"),
  changed: msg("changed since then"),
  locked: msg("needs its password"),
  unreadable: msg("cannot be read"),
  relaid: msg("would now have different pages"),
  noOffice: msg("needs an office program"),
};

export function ProblemFiles({ work }: { work: Unfinished }) {
  const [typed, setTyped] = useState<Record<number, string>>({});
  if (!work.problems) return null;
  const { path, list, passwords } = work.problems;
  const locked = list.some((p) => p.reason === "locked");
  const retry = () => void work.open(path, { ...passwords, ...typed });
  const close = () => {
    setTyped({});
    work.closeProblems();
  };
  return (
    <div role="dialog" aria-modal aria-label={t("Some files cannot be used")} className="fixed inset-0 z-40 flex items-center justify-center bg-bg/85" onKeyDown={(e) => e.key === "Escape" && close()}>
      <form
        className="flex flex-col gap-4 w-[560px] max-h-[80vh] border border-line-strong rounded-md bg-panel p-5"
        onSubmit={(e) => {
          e.preventDefault();
          retry();
        }}
      >
        <span className="label !text-text">{t("Some files cannot be used")}</span>
        <ul className="flex flex-col border border-line divide-y divide-line overflow-y-auto min-h-0">
          {list.map((p) => (
            <li key={p.file} className="flex items-center gap-3 px-3 py-2">
              <span className="flex-1 min-w-0 truncate num text-[12px]" title={p.path}>
                {p.name}
              </span>
              <span className="text-[11px] text-warn whitespace-nowrap">{t(REASONS[p.reason])}</span>
              {p.reason === "locked" && (
                <input
                  type="password"
                  className="field !w-40 shrink-0"
                  placeholder={t("password")}
                  aria-label={t("Password for {name}", { name: p.name })}
                  autoComplete="off"
                  value={typed[p.file] ?? ""}
                  onChange={(e) => setTyped({ ...typed, [p.file]: e.target.value })}
                />
              )}
            </li>
          ))}
        </ul>
        <p className="text-[12px] text-muted">{t("Their pages are left out if you go on without them.")}</p>
        <div className="flex justify-end gap-2">
          <Button variant="ghost" onClick={close}>
            {t("Cancel")}
          </Button>
          <Button
            onClick={() => {
              void work.open(path, { ...passwords, ...typed }, true);
              setTyped({});
            }}
          >
            {t("Go on without them")}
          </Button>
          <Button type="submit" variant="primary" autoFocus={!locked}>
            {t("Try again")}
          </Button>
        </div>
      </form>
    </div>
  );
}
