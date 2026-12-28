// What happens when an export ends: a sound, the folder, sleep. All off by default.
import { keep } from "./saved";

export interface WhenDone {
  sound: boolean;
  openFolder: boolean;
  sleep: boolean;
}

export type Outcome = "done" | "failed" | "cancelled";

const KEY = "pdf-anvil.whenDone";
export const SLEEP_SECONDS = 30;

export function savedWhenDone(): WhenDone {
  let v: Partial<WhenDone> = {};
  try {
    v = JSON.parse(localStorage.getItem(KEY) || "{}") ?? {};
  } catch {
    // Unreadable entry: everything off.
  }
  return { sound: v.sound === true, openFolder: v.openFolder === true, sleep: v.sleep === true };
}

export const storeWhenDone = (v: WhenDone) => keep(KEY, JSON.stringify(v));

/** What to do once an export has ended. A failure still makes the sound, as it needs a look. */
export function onFinish(want: WhenDone, outcome: Outcome): WhenDone {
  return { sound: want.sound && outcome !== "cancelled", openFolder: want.openFolder && outcome === "done", sleep: want.sleep && outcome === "done" };
}

/** Whether the countdown may go on (or end in sleep): only while nothing new has been started. */
export const maySleep = (work: { atEnd: number; now: number; busy: boolean }) => !work.busy && work.now === work.atEnd;

/** Two short tones, made on the spot. */
export function playDone(): void {
  try {
    const audio = new AudioContext();
    const gain = audio.createGain();
    gain.connect(audio.destination);
    gain.gain.value = 0;
    for (const [at, pitch] of [[0, 660], [0.16, 880]]) {
      const tone = audio.createOscillator();
      tone.frequency.value = pitch;
      tone.connect(gain);
      const start = audio.currentTime + at;
      gain.gain.setValueAtTime(0, start);
      gain.gain.linearRampToValueAtTime(0.18, start + 0.01);
      gain.gain.exponentialRampToValueAtTime(0.001, start + 0.14);
      tone.start(start);
      tone.stop(start + 0.15);
      if (at) tone.onended = () => void audio.close();
    }
  } catch {
    // No sound output.
  }
}
