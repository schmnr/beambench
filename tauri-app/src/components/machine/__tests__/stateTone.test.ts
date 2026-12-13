import { describe, expect, it } from 'vitest';
import type { MachineRunState, SessionState } from '../../../types/machine';
import {
  SESSION_STATE_DOT_CLASSES,
  STATE_TONE_DOT_CLASS,
  STATE_TONE_TEXT_CLASS,
  stateTone,
  type StateTone,
} from '../stateColors';

const SESSION_TONES: ReadonlyArray<readonly [SessionState, StateTone]> = [
  ['disconnected', 'neutral'],
  ['connecting', 'busy'],
  ['transport_open', 'busy'],
  ['waiting_for_banner', 'busy'],
  ['validating', 'busy'],
  ['ready', 'ready'],
  ['running', 'running'],
  ['paused', 'paused'],
  ['alarm', 'alarm'],
  ['error', 'alarm'],
];

describe('stateTone', () => {
  it.each(SESSION_TONES)('maps session %s to %s', (session, tone) => {
    expect(stateTone(session)).toBe(tone);
    expect(stateTone(session, null)).toBe(tone);
  });

  it('lets an alarm run state override every session state', () => {
    for (const [session] of SESSION_TONES) {
      expect(stateTone(session, 'alarm')).toBe('alarm');
    }
  });

  it.each(['hold', 'door'] as const)('lets a %s run state override to paused', (run) => {
    expect(stateTone('ready', run)).toBe('paused');
    expect(stateTone('running', run)).toBe('paused');
  });

  it('keeps the session tone for other run states', () => {
    const others: MachineRunState[] = ['idle', 'run', 'jog', 'home', 'sleep', 'check', 'unknown'];
    for (const run of others) {
      expect(stateTone('ready', run)).toBe('ready');
      expect(stateTone('running', run)).toBe('running');
    }
  });

  it('defines exactly six tones', () => {
    expect(Object.keys(STATE_TONE_DOT_CLASS).sort()).toEqual(
      ['alarm', 'busy', 'neutral', 'paused', 'ready', 'running'],
    );
    expect(Object.keys(STATE_TONE_TEXT_CLASS).sort()).toEqual(
      Object.keys(STATE_TONE_DOT_CLASS).sort(),
    );
  });

  it('uses the agreed dot colours', () => {
    expect(STATE_TONE_DOT_CLASS).toEqual({
      neutral: 'bg-bb-text-dim',
      busy: 'bg-bb-text-dim animate-pulse motion-reduce:animate-none',
      ready: 'bg-bb-state-ready',
      running: 'bg-bb-accent',
      paused: 'bg-bb-warning',
      alarm: 'bg-bb-error',
    });
  });

  it('derives the session dot map from the tones', () => {
    for (const [session, tone] of SESSION_TONES) {
      expect(SESSION_STATE_DOT_CLASSES[session]).toBe(STATE_TONE_DOT_CLASS[tone]);
    }
  });
});
