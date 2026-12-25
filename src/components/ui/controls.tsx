// Shared controls in the ytdlp-gui idiom: segmented radios, chip toggles, flat buttons.
import type { ButtonHTMLAttributes, CSSProperties, ReactNode } from "react";

export function cx(...c: (string | false | null | undefined)[]) {
  return c.filter(Boolean).join(" ");
}

export interface SegmentOption<T extends string> {
  value: T;
  label: string;
  note?: string;
  disabled?: boolean;
}

export function Segmented<T extends string>({
  value,
  options,
  onChange,
  size = "md",
  ariaLabel,
}: {
  value: T;
  options: SegmentOption<T>[];
  onChange: (v: T) => void;
  size?: "sm" | "md";
  ariaLabel: string;
}) {
  return (
    <div role="radiogroup" aria-label={ariaLabel} className="inline-flex w-fit max-w-full shrink-0 border border-line-strong rounded-xs overflow-hidden">
      {options.map((o, i) => {
        const on = o.value === value;
        return (
          <button
            key={o.value}
            type="button"
            role="radio"
            aria-checked={on}
            disabled={o.disabled}
            onClick={() => onChange(o.value)}
            className={cx(
              "text-left transition-colors disabled:opacity-50 disabled:cursor-not-allowed",
              i > 0 && "border-l border-line-strong",
              size === "sm" ? "px-2.5 py-1 text-[11px]" : "px-3 py-1.5 text-[12px]",
              on ? "bg-text text-bg" : "bg-bg text-muted hover:text-text hover:bg-raised active:bg-line-strong",
            )}
          >
            <span className="font-semibold">{o.label}</span>
            {o.note && <span className={cx("block num text-[11px]", on ? "opacity-70" : "opacity-60")}>{o.note}</span>}
          </button>
        );
      })}
    </div>
  );
}

export function Chip({ checked, onChange, children, title, tone = "accent" }: { checked: boolean; onChange: (v: boolean) => void; children: ReactNode; title?: string; tone?: "accent" | "err" }) {
  return (
    <label title={title} className="relative inline-flex cursor-pointer select-none">
      <input type="checkbox" className="peer absolute opacity-0 w-px h-px" checked={checked} onChange={(e) => onChange(e.target.checked)} />
      <span
        className={cx(
          "inline-flex items-center gap-2 px-2.5 py-1.5 rounded-xs border text-[12px] transition-colors peer-focus-visible:outline-2 peer-focus-visible:outline-accent",
          checked ? "border-dim text-text" : "border-line-strong text-muted hover:text-text hover:border-dim active:bg-raised",
        )}
      >
        <span className="check" data-on={checked || undefined} style={tone === "err" ? ({ "--check": "var(--color-err)" } as CSSProperties) : undefined} />
        {children}
      </span>
    </label>
  );
}

type BtnVariant = "default" | "primary" | "danger" | "ghost";

export function Button({ variant = "default", size = "md", className, children, ...rest }: ButtonHTMLAttributes<HTMLButtonElement> & { variant?: BtnVariant; size?: "sm" | "md" }) {
  return (
    <button
      type="button"
      {...rest}
      className={cx(
        "inline-flex items-center justify-center gap-1.5 whitespace-nowrap rounded-xs border font-semibold uppercase tracking-[0.08em] transition-colors",
        "focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent disabled:opacity-50 disabled:cursor-not-allowed",
        size === "sm" ? "h-7 px-2.5 text-[11px]" : "h-8 px-3.5 text-[11px]",
        variant === "primary" && "bg-accent border-accent text-accent-ink hover:enabled:bg-[#ff8078] hover:enabled:border-[#ff8078] active:enabled:bg-[#e8463d]",
        variant === "default" && "bg-raised border-line-strong text-text hover:enabled:bg-line-strong hover:enabled:border-dim active:enabled:bg-bg",
        variant === "danger" && "bg-raised border-line-strong text-text hover:enabled:border-err hover:enabled:text-err active:enabled:bg-bg",
        variant === "ghost" && "bg-transparent border-transparent text-muted hover:enabled:text-text hover:enabled:bg-raised active:enabled:bg-bg",
        className,
      )}
    >
      {children}
    </button>
  );
}

export function IconButton({ label, children, className, tone, ...rest }: ButtonHTMLAttributes<HTMLButtonElement> & { label: string; tone?: "err" }) {
  return (
    <button
      type="button"
      title={label}
      aria-label={label}
      {...rest}
      className={cx(
        "inline-flex items-center justify-center w-7 h-7 rounded-xs border border-line-strong bg-panel/95 text-muted transition-colors",
        tone === "err" ? "hover:enabled:text-err hover:enabled:border-err active:enabled:bg-bg" : "hover:enabled:text-text hover:enabled:border-dim hover:enabled:bg-raised active:enabled:bg-bg",
        "disabled:opacity-50",
        className,
      )}
    >
      {children}
    </button>
  );
}

/** Collapsible panel with an uppercase tracked heading (advanced sidebar sections). */
export function Panel({ title, note, children, defaultOpen = true, accent }: { title: string; note?: ReactNode; children: ReactNode; defaultOpen?: boolean; accent?: "err" | "warn" }) {
  return (
    <details open={defaultOpen} className="group border-b border-line">
      <summary className="flex items-center gap-2 px-4 py-2.5 cursor-pointer list-none hover:bg-raised/40 [&::-webkit-details-marker]:hidden">
        <span className={cx("w-1 h-3", accent === "err" ? "bg-err" : accent === "warn" ? "bg-warn" : "bg-accent")} />
        <span className="label">{title}</span>
        {note && <span className="ml-auto num text-[11px] text-dim whitespace-nowrap">{note}</span>}
        <span className={cx("text-dim text-[11px] transition-transform group-open:rotate-90", !note && "ml-auto")}>▸</span>
      </summary>
      <div className="px-4 pb-4 pt-1 flex flex-col gap-3">{children}</div>
    </details>
  );
}

export function Slider({ label, value, min, max, step = 1, unit, onChange }: { label: string; value: number; min: number; max: number; step?: number; unit?: string; onChange: (v: number) => void }) {
  return (
    <label className="flex flex-col gap-1.5">
      <span className="flex items-baseline justify-between">
        <span className="label">{label}</span>
        <span className="num text-[12px] text-text">
          {value}
          {unit && <span className="text-dim"> {unit}</span>}
        </span>
      </span>
      <input type="range" min={min} max={max} step={step} value={value} onChange={(e) => onChange(Number(e.target.value))} />
    </label>
  );
}
