/**
 * Synthesized Web Audio cues for unattended laser job completion and failure.
 * Uses only the WebView's built-in AudioContext — no bundled audio assets or
 * native audio libraries — and fails silently when audio is unavailable.
 */

type AudioContextCtor = typeof AudioContext;

interface ToneStep {
  frequencyHz: number;
  startOffsetSecs: number;
  durationSecs: number;
  peakGain: number;
  type: OscillatorType;
}

// Pleasant two-note rising chime (A5 -> D6): clearly audible across a workshop
// without being harsh.
const COMPLETED_TONES: readonly ToneStep[] = [
  { frequencyHz: 880, startOffsetSecs: 0, durationSecs: 0.11, peakGain: 0.16, type: 'sine' },
  { frequencyHz: 1174.66, startOffsetSecs: 0.1, durationSecs: 0.2, peakGain: 0.18, type: 'sine' },
];

// Distinct two-note descending alert (C5 -> F4) so an error is immediately
// distinguishable from a clean completion without looking at the screen.
const FAILED_TONES: readonly ToneStep[] = [
  { frequencyHz: 523.25, startOffsetSecs: 0, durationSecs: 0.14, peakGain: 0.18, type: 'triangle' },
  { frequencyHz: 349.23, startOffsetSecs: 0.14, durationSecs: 0.24, peakGain: 0.2, type: 'triangle' },
];

let sharedContext: AudioContext | null = null;

function getAudioContextCtor(): AudioContextCtor | null {
  if (typeof window === 'undefined') return null;
  const win = window as Window & {
    AudioContext?: AudioContextCtor;
    webkitAudioContext?: AudioContextCtor;
  };
  return win.AudioContext ?? win.webkitAudioContext ?? null;
}

function getOrCreateAudioContext(): AudioContext | null {
  const Ctor = getAudioContextCtor();
  if (!Ctor) return null;
  if (sharedContext && sharedContext.state !== 'closed') {
    return sharedContext;
  }
  try {
    sharedContext = new Ctor();
    return sharedContext;
  } catch {
    sharedContext = null;
    return null;
  }
}

function scheduleTones(ctx: AudioContext, tones: readonly ToneStep[]): void {
  const baseTime = ctx.currentTime;
  for (const tone of tones) {
    const start = baseTime + tone.startOffsetSecs;
    const end = start + tone.durationSecs;
    const osc = ctx.createOscillator();
    const gain = ctx.createGain();
    osc.type = tone.type;
    osc.frequency.setValueAtTime(tone.frequencyHz, start);

    // Short attack + exponential tail avoids speaker clicks.
    gain.gain.setValueAtTime(0.0001, start);
    gain.gain.exponentialRampToValueAtTime(tone.peakGain, start + 0.012);
    gain.gain.exponentialRampToValueAtTime(0.0001, end);

    osc.connect(gain);
    gain.connect(ctx.destination);
    osc.start(start);
    osc.stop(end + 0.01);
  }
}

function playTones(tones: readonly ToneStep[]): boolean {
  const ctx = getOrCreateAudioContext();
  if (!ctx) return false;
  try {
    if (ctx.state === 'suspended' && typeof ctx.resume === 'function') {
      void ctx.resume().then(() => {
        if (ctx.state === 'running') {
          scheduleTones(ctx, tones);
        }
      }).catch(() => {});
      return true;
    }
    scheduleTones(ctx, tones);
    return true;
  } catch {
    return false;
  }
}

/**
 * Call synchronously inside a user gesture (e.g. clicking Start or Test) so
 * WebView autoplay policies allow the completion chime to play later when the
 * window is in the background.
 */
export function unlockJobAudio(): void {
  const ctx = getOrCreateAudioContext();
  if (!ctx) return;
  try {
    if (ctx.state === 'suspended' && typeof ctx.resume === 'function') {
      void ctx.resume().catch(() => {});
    }
  } catch {
    // Non-fatal: audio cues are best-effort.
  }
}

export function playJobCompletedSound(): boolean {
  return playTones(COMPLETED_TONES);
}

export function playJobFailedSound(): boolean {
  return playTones(FAILED_TONES);
}

export function resetJobAudioForTests(): void {
  sharedContext = null;
}
