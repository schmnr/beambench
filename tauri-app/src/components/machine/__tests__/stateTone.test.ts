import { describe, expect, it } from 'vitest';
import type { SessionState } from '../../../types/machine';
import {
  SESSION_STATE_DOT_CLASSES,
  STATE_TONE_DOT_CLASS,
  STATE_TONE_TEXT_CLASS,
  movingRunState,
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

  it.each(['run', 'jog', 'home', 'check'] as const)('reads a ready machine that is moving (%s) as running', (run) => {
    expect(stateTone('ready', run)).toBe('running');
    expect(stateTone('running', run)).toBe('running');
  });

  it('keeps a ready machine ready while it is idle, asleep or unknown', () => {
    for (const run of ['idle', 'sleep', 'unknown'] as const) {
      expect(stateTone('ready', run)).toBe('ready');
      expect(stateTone('running', run)).toBe('running');
    }
  });

  it('never turns a session that is not ready teal from a stale run state', () => {
    const notReady: SessionState[] = [
      'disconnected', 'connecting', 'transport_open', 'waiting_for_banner', 'validating', 'error', 'paused', 'alarm',
    ];
    for (const session of notReady) {
      for (const run of ['run', 'jog', 'home', 'check'] as const) {
        expect(stateTone(session, run), `${session}/${run}`).toBe(stateTone(session));
      }
    }
  });

  it('names the run state as the label of a ready machine only while that run state sets the colour', () => {
    for (const run of ['run', 'jog', 'home', 'check'] as const) {
      expect(movingRunState('ready', run)).toBe(run);
      expect(movingRunState('running', run)).toBeNull();
      expect(movingRunState('connecting', run)).toBeNull();
    }
    for (const run of ['hold', 'door'] as const) {
      expect(movingRunState('ready', run)).toBe(run);
      expect(movingRunState('running', run)).toBe(run);
      expect(movingRunState('paused', run)).toBe(run);
      expect(movingRunState('disconnected', run)).toBeNull();
      expect(movingRunState('alarm', run)).toBeNull();
    }
    for (const run of ['idle', 'alarm', 'sleep', 'unknown'] as const) {
      expect(movingRunState('ready', run)).toBeNull();
    }
    expect(movingRunState('ready', null)).toBeNull();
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
