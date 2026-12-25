// A yes/no question inside the window. The system's message boxes need an extra program on Linux.
import { useEffect, useRef } from "react";
import { Button } from "./ui/controls";

export interface QuestionProps {
  text: string;
  yes: string;
  no: string;
  /** False for `no`, Escape and Enter right after it opened. */
  onAnswer: (yes: boolean) => void;
}

export function Question({ text, yes, no, onAnswer }: QuestionProps) {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    if (!ref.current?.open) ref.current?.showModal();
  }, []);
  return (
    <dialog
      ref={ref}
      role="alertdialog"
      aria-label={text}
      className="m-auto w-[460px] max-w-[92vw] rounded-md border border-line-strong bg-panel text-text backdrop:bg-black/70"
      onCancel={(e) => {
        e.preventDefault();
        onAnswer(false);
      }}
    >
      <div className="flex flex-col gap-4 p-4">
        <p className="m-0 max-h-[50vh] overflow-y-auto text-[13px] leading-relaxed whitespace-pre-line [overflow-wrap:anywhere]">{text}</p>
        <div className="flex justify-end gap-2">
          <Button autoFocus onClick={() => onAnswer(false)}>
            {no}
          </Button>
          <Button variant="primary" onClick={() => onAnswer(true)}>
            {yes}
          </Button>
        </div>
      </div>
    </dialog>
  );
}
