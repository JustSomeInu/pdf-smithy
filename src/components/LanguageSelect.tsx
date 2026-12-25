import { t, type Language } from "../lib/i18n";

/** Languages are named in themselves, so that everyone finds their own. */
export function LanguageSelect({ value, onChange }: { value: Language; onChange: (l: Language) => void }) {
  return (
    <select className="field !w-auto shrink-0 !py-1.5 !font-sans cursor-pointer" aria-label={t("Language of the app")} title={t("Language of the app")} value={value} onChange={(e) => onChange(e.target.value as Language)}>
      <option value="auto">{t("Automatic")}</option>
      <option value="en">English</option>
      <option value="de">Deutsch</option>
    </select>
  );
}
