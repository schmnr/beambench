import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  playJobCompletedSound,
  playJobFailedSound,
  resetJobAudioForTests,
  unlockJobAudio,
} from '../jobSound';

function installMockAudioContext(initialState: AudioContextState = 'running') {
  const oscillators: Array<{
    type: OscillatorType;
    frequency: { setValueAtTime: ReturnType<typeof vi.fn> };
    start: ReturnType<typeof vi.fn>;
    stop: ReturnType<typeof vi.fn>;
    connect: ReturnType<typeof vi.fn>;
  }> = [];
  const gains: Array<{
    gain: {
      setValueAtTime: ReturnType<typeof vi.fn>;
      exponentialRampToValueAtTime: ReturnType<typeof vi.fn>;
    };
    connect: ReturnType<typeof vi.fn>;
  }> = [];

  let state: AudioContextState = initialState;
  const resume = vi.fn(async () => {
    state = 'running';
  });

  class FakeAudioContext {
    currentTime = 1.0;
    destination = {};
    get state() {
      return state;
    }
    resume = resume;
    createOscillator() {
      const osc = {
        type: 'sine' as OscillatorType,
        frequency: { setValueAtTime: vi.fn() },
        start: vi.fn(),
        stop: vi.fn(),
        connect: vi.fn(),
      };
      oscillators.push(osc);
      return osc;
    }
    createGain() {
      const g = {
        gain: {
          setValueAtTime: vi.fn(),
          exponentialRampToValueAtTime: vi.fn(),
        },
        connect: vi.fn(),
      };
      gains.push(g);
      return g;
    }
  }

  vi.stubGlobal('AudioContext', FakeAudioContext);
  return { oscillators, gains, resume };
}

afterEach(() => {
  resetJobAudioForTests();
  vi.unstubAllGlobals();
});

describe('jobSound', () => {
  it('returns false without throwing when Web Audio is unavailable', () => {
    vi.stubGlobal('AudioContext', undefined);
    vi.stubGlobal('webkitAudioContext', undefined);
    expect(() => unlockJobAudio()).not.toThrow();
    expect(playJobCompletedSound()).toBe(false);
    expect(playJobFailedSound()).toBe(false);
  });

  it('plays a rising two-tone chime on job completion', () => {
    const { oscillators } = installMockAudioContext('running');
    expect(playJobCompletedSound()).toBe(true);
    expect(oscillators).toHaveLength(2);
    expect(oscillators[0].frequency.setValueAtTime).toHaveBeenCalledWith(880, 1.0);
    expect(oscillators[1].frequency.setValueAtTime).toHaveBeenCalledWith(1174.66, 1.1);
    expect(oscillators[0].start).toHaveBeenCalledOnce();
    expect(oscillators[1].stop).toHaveBeenCalledOnce();
  });

  it('plays a distinct descending alert on job failure', () => {
    const { oscillators } = installMockAudioContext('running');
    expect(playJobFailedSound()).toBe(true);
    expect(oscillators).toHaveLength(2);
    expect(oscillators[0].type).toBe('triangle');
    expect(oscillators[0].frequency.setValueAtTime).toHaveBeenCalledWith(523.25, 1.0);
    expect(oscillators[1].frequency.setValueAtTime).toHaveBeenCalledWith(349.23, expect.closeTo(1.14, 5));
  });

  it('resumes a suspended AudioContext on unlock and when playing', async () => {
    const { oscillators, resume } = installMockAudioContext('suspended');
    unlockJobAudio();
    expect(resume).toHaveBeenCalledOnce();
    await Promise.resolve();
    expect(playJobCompletedSound()).toBe(true);
    expect(oscillators).toHaveLength(2);
  });
});
