// Covers the app for the last seconds before the computer goes to sleep.
import { useEffect, useState } from "react";
import { Moon } from "lucide-react";
import { SLEEP_SECONDS } from "../lib/finish";
import { t } from "../lib/i18n";
import { Button } from "./ui/controls";

export function SleepCountdown({ onCancel, onEnd }: { onCancel: () => void; onEnd: () => void }) {
  const [left, setLeft] = useState(SLEEP_SECONDS);
  useEffect(() => {
    const end = Date.now() + SLEEP_SECONDS * 1000;
    const timer = setInterval(() => {
      const s = Math.max(0, Math.ceil((end - Date.now()) / 1000));
      setLeft(s);
      if (s === 0) {
        clearInterval(timer);
        onEnd();
      }
    }, 250);
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onCancel();
    window.addEventListener("keydown", onKey);
    return () => {
      clearInterval(timer);
      window.removeEventListener("keydown", onKey);
    };
  }, []);
  return (
    <div role="alertdialog" aria-label={t("The computer goes to sleep")} className="fixed inset-0 z-[60] flex flex-col items-center justify-center gap-6 bg-bg/95">
      <Moon size={36} strokeWidth={1.5} className="text-accent" />
      <span className="label !text-text !text-[12px]">{t("Export finished. The computer goes to sleep in")}</span>
      <span className="num text-[64px] leading-none text-text">{left}</span>
      <Button variant="primary" autoFocus className="!h-14 !px-14 !text-[15px]" onClick={onCancel}>
        {t("Cancel")}
      </Button>
    </div>
  );
}
