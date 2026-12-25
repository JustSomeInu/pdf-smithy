// Adds a signature: drawn with the mouse or trackpad, or read from a PNG / JPEG file.
import { useEffect, useRef, useState, type PointerEvent as RPointerEvent } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { FolderOpen, Undo2 } from "lucide-react";
import { api, shownError, type InkColor, type SignatureImage } from "../../lib/api";
import { basename } from "../../lib/format";
import { INKS } from "../../lib/placed";
import { Button, Chip, Segmented, cx } from "../ui/controls";
import { t } from "../../lib/i18n";

type Stroke = { x: number; y: number }[];

const PAD = { w: 528, h: 200 };
const PEN = 2.6;

function drawStrokes(ctx: CanvasRenderingContext2D, strokes: Stroke[], color: string) {
  ctx.strokeStyle = ctx.fillStyle = color;
  ctx.lineWidth = PEN;
  ctx.lineCap = ctx.lineJoin = "round";
  for (const s of strokes) {
    ctx.beginPath();
    if (s.length === 1) {
      ctx.arc(s[0].x, s[0].y, PEN / 2, 0, 2 * Math.PI);
      ctx.fill();
      continue;
    }
    // Curves through the midpoints, so coarse pointer steps do not show as corners.
    ctx.moveTo(s[0].x, s[0].y);
    for (let i = 1; i < s.length - 1; i++) ctx.quadraticCurveTo(s[i].x, s[i].y, (s[i].x + s[i + 1].x) / 2, (s[i].y + s[i + 1].y) / 2);
    ctx.lineTo(s[s.length - 1].x, s[s.length - 1].y);
    ctx.stroke();
  }
}

/** The drawing cut to its ink, on a transparent background, sharp enough for print. */
function strokesToImage(strokes: Stroke[], color: string): SignatureImage {
  const xs = strokes.flatMap((s) => s.map((p) => p.x));
  const ys = strokes.flatMap((s) => s.map((p) => p.y));
  const [x0, y0] = [Math.min(...xs) - PEN, Math.min(...ys) - PEN];
  const [w, h] = [Math.max(...xs) + PEN - x0, Math.max(...ys) + PEN - y0];
  const scale = Math.min(4, 1200 / Math.max(w, h));
  const canvas = document.createElement("canvas");
  canvas.width = Math.ceil(w * scale);
  canvas.height = Math.ceil(h * scale);
  const ctx = canvas.getContext("2d")!;
  ctx.scale(scale, scale);
  ctx.translate(-x0, -y0);
  drawStrokes(ctx, strokes, color);
  return { url: canvas.toDataURL("image/png"), w: canvas.width, h: canvas.height };
}

export function SignatureDialog({ onAdd, onClose }: { onAdd: (image: SignatureImage, remember: boolean) => void; onClose: () => void }) {
  const ref = useRef<HTMLDialogElement>(null);
  const [mode, setMode] = useState<"draw" | "import">("draw");
  const [remember, setRemember] = useState(false);

  const canvas = useRef<HTMLCanvasElement>(null);
  const [strokes, setStrokes] = useState<Stroke[]>([]);
  const current = useRef<Stroke | null>(null);
  const [color, setColor] = useState<InkColor>("blue");

  const [file, setFile] = useState<string | null>(null);
  const [clear, setClear] = useState(true);
  const [image, setImage] = useState<SignatureImage | null>(null);
  const [error, setError] = useState<string | null>(null);
  const request = useRef(0);

  useEffect(() => {
    if (!ref.current?.open) ref.current?.showModal();
  }, []);

  const redraw = () => {
    const c = canvas.current;
    if (!c) return;
    const dpr = window.devicePixelRatio || 1;
    if (c.width !== Math.round(PAD.w * dpr)) {
      c.width = Math.round(PAD.w * dpr);
      c.height = Math.round(PAD.h * dpr);
    }
    const ctx = c.getContext("2d")!;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, PAD.w, PAD.h);
    drawStrokes(ctx, current.current ? [...strokes, current.current] : strokes, INKS[color]);
  };
  useEffect(redraw, [strokes, color, mode]);

  const point = (e: { clientX: number; clientY: number }) => {
    const r = canvas.current!.getBoundingClientRect();
    return { x: ((e.clientX - r.left) / r.width) * PAD.w, y: ((e.clientY - r.top) / r.height) * PAD.h };
  };
  const onDown = (e: RPointerEvent<HTMLCanvasElement>) => {
    if (e.button !== 0) return;
    e.currentTarget.setPointerCapture(e.pointerId);
    current.current = [point(e)];
    redraw();
  };
  const onMove = (e: RPointerEvent<HTMLCanvasElement>) => {
    if (!current.current) return;
    const steps = e.nativeEvent.getCoalescedEvents?.() ?? [];
    current.current.push(...(steps.length ? steps : [e]).map(point));
    redraw();
  };
  const onUp = () => {
    const s = current.current;
    current.current = null;
    if (s) setStrokes((all) => [...all, s]);
  };

  const load = async (path: string, clearBackground: boolean) => {
    const id = ++request.current;
    setError(null);
    try {
      const img = await api.importSignature(path, clearBackground);
      if (id === request.current) setImage(img);
    } catch (e) {
      if (id !== request.current) return;
      setImage(null);
      setError(shownError(e));
    }
  };
  const choose = async () => {
    const path = await open({ title: t("Choose a signature picture"), multiple: false, filters: [{ name: t("PNG or JPEG"), extensions: ["png", "jpg", "jpeg", "PNG", "JPG", "JPEG"] }] });
    if (typeof path !== "string") return;
    // A PNG usually comes cut out already; a photo or scan never does.
    const clearBackground = !path.toLowerCase().endsWith(".png");
    setFile(path);
    setClear(clearBackground);
    await load(path, clearBackground);
  };

  const ready = mode === "draw" ? strokes.length > 0 : !!image;
  const add = () => {
    if (mode === "draw") onAdd(strokesToImage(strokes, INKS[color]), remember);
    else if (image) onAdd(image, remember);
  };

  return (
    <dialog
      ref={ref}
      aria-label={t("Add a signature")}
      className="m-auto w-[560px] max-w-[95vw] bg-panel text-text border border-line-strong rounded-md p-0 backdrop:bg-black/70"
      onClose={onClose}
      onKeyDown={(e) => {
        // The page behind has its own keys.
        e.stopPropagation();
        if (mode === "draw" && (e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "z") {
          e.preventDefault();
          setStrokes((s) => s.slice(0, -1));
        }
      }}
    >
      <div className="flex flex-col gap-3 p-4">
        <div className="flex items-center gap-3">
          <span className="label">{t("Add a signature")}</span>
          <div className="ml-auto">
            <Segmented
              ariaLabel={t("How to add the signature")}
              size="sm"
              value={mode}
              onChange={setMode}
              options={[
                { value: "draw", label: t("Draw") },
                { value: "import", label: t("Import picture") },
              ]}
            />
          </div>
        </div>

        {mode === "draw" ? (
          <>
            <div className="relative bg-white border border-line-strong" style={{ aspectRatio: `${PAD.w} / ${PAD.h}` }}>
              <div className="absolute left-6 right-6 bottom-12 border-b border-[#c3c8d0] pointer-events-none" />
              {strokes.length === 0 && !current.current && <span className="absolute left-6 bottom-6 text-[11px] text-[#6b7280] pointer-events-none">{t("Sign here with the mouse or trackpad")}</span>}
              <canvas
                ref={canvas}
                aria-label={t("Drawing area")}
                className="absolute inset-0 w-full h-full cursor-crosshair touch-none"
                onPointerDown={onDown}
                onPointerMove={onMove}
                onPointerUp={onUp}
                onPointerCancel={onUp}
              />
            </div>
            <div className="flex items-center gap-3">
              <span className="label">{t("Ink")}</span>
              {(Object.keys(INKS) as InkColor[]).map((c) => (
                <button
                  key={c}
                  type="button"
                  aria-label={c === "black" ? t("black ink") : t("blue ink")}
                  aria-pressed={color === c}
                  onClick={() => setColor(c)}
                  className={cx("w-6 h-6 rounded-xs border-2", color === c ? "border-text" : "border-line-strong")}
                  style={{ background: INKS[c] }}
                />
              ))}
              <Button size="sm" className="ml-auto" disabled={!strokes.length} onClick={() => setStrokes((s) => s.slice(0, -1))}>
                <Undo2 size={12} strokeWidth={1.5} /> {t("Undo stroke")}
              </Button>
              <Button size="sm" disabled={!strokes.length} onClick={() => setStrokes([])}>
                {t("Clear")}
              </Button>
            </div>
          </>
        ) : (
          <>
            <div className="relative flex items-center justify-center p-4 bg-[#dde2ea] border border-line-strong" style={{ aspectRatio: `${PAD.w} / ${PAD.h}` }}>
              {image ? (
                <img src={image.url} alt={t("Imported signature")} className="absolute inset-4 w-[calc(100%-2rem)] h-[calc(100%-2rem)] object-contain" />
              ) : (
                <span className="text-[12px] text-[#4b5563] text-center">{error ?? t("Choose a PNG or JPEG with your signature on it.")}</span>
              )}
            </div>
            <div className="flex items-center gap-3 min-w-0">
              <Button size="sm" onClick={choose}>
                <FolderOpen size={12} strokeWidth={1.5} /> {t("Choose file")}
              </Button>
              <span className="num text-[11px] text-muted truncate">{file ? basename(file) : ""}</span>
              <div className="ml-auto shrink-0">
                <Chip
                  checked={clear}
                  onChange={(v) => {
                    setClear(v);
                    if (file) void load(file, v);
                  }}
                >
                  {t("Make paper transparent")}
                </Chip>
              </div>
            </div>
          </>
        )}

        <div className="flex flex-col gap-2 border-t border-line pt-3">
          <div>
            <Chip checked={remember} onChange={setRemember}>
              {t("Remember on this computer")}
            </Chip>
          </div>
          <p className="text-[11px] text-muted">
            {remember ? t("Stored unencrypted in this app’s settings on this computer, until you remove it.") : t("Kept only until you close the app.")} {t("This is a picture of your signature, not a certificate-based digital signature.")}
          </p>
        </div>
        <div className="flex justify-end gap-2">
          <Button variant="ghost" onClick={onClose}>
            {t("Cancel")}
          </Button>
          <Button variant="primary" disabled={!ready} onClick={add}>
            {t("Add")}
          </Button>
        </div>
      </div>
    </dialog>
  );
}
