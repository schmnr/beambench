import { readFileSync } from 'node:fs';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { invoke } from '@tauri-apps/api/core';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));

import { jobRecoveryService, jobContinueRefusal } from '../jobRecoveryService';

beforeEach(() => {
  vi.mocked(invoke).mockReset();
});

describe('jobRecoveryService', () => {
  it('get invokes get_job_recovery', async () => {
    vi.mocked(invoke).mockResolvedValue(null);
    expect(await jobRecoveryService.get()).toBeNull();
    expect(invoke).toHaveBeenCalledWith('get_job_recovery');
  });

  it('discard invokes discard_job_recovery', async () => {
    vi.mocked(invoke).mockResolvedValue(undefined);
    await jobRecoveryService.discard();
    expect(invoke).toHaveBeenCalledWith('discard_job_recovery');
  });

  it('check invokes check_job_continue', async () => {
    vi.mocked(invoke).mockResolvedValue({ restart_points: [], suggested: 0 });
    await jobRecoveryService.check();
    expect(invoke).toHaveBeenCalledWith('check_job_continue');
  });

  it('start passes restartLine', async () => {
    vi.mocked(invoke).mockResolvedValue({});
    await jobRecoveryService.start(42);
    expect(invoke).toHaveBeenCalledWith('start_job_continue', { restartLine: 42 });
  });

  it('frame passes restartLine', async () => {
    vi.mocked(invoke).mockResolvedValue({});
    await jobRecoveryService.frame(42);
    expect(invoke).toHaveBeenCalledWith('frame_job_continue_remainder', { restartLine: 42 });
  });

  it('registers all five commands as local machine commands', () => {
    const source = readFileSync(`${process.cwd()}/src/services/invoke.ts`, 'utf8');
    for (const name of [
      'get_job_recovery',
      'discard_job_recovery',
      'check_job_continue',
      'start_job_continue',
      'frame_job_continue_remainder',
    ]) {
      expect(source).toContain(`'${name}'`);
    }
  });

  it('registers all five commands with Tauri', () => {
    const source = readFileSync(`${process.cwd()}/src-tauri/src/main.rs`, 'utf8');
    for (const name of [
      'get_job_recovery',
      'discard_job_recovery',
      'check_job_continue',
      'start_job_continue',
      'frame_job_continue_remainder',
    ]) {
      expect(source).toMatch(new RegExp(`commands::machine::${name}\\b`));
    }
  });
});

describe('jobContinueRefusal', () => {
  it('reads details from a structured service error', () => {
    expect(
      jobContinueRefusal({ code: 'invalid_state', message: 'x', details: { blocker: 'rotary' } }),
    ).toEqual({ blocker: 'rotary', needsHome: false, nothingLeft: false });
    expect(
      jobContinueRefusal({ code: 'invalid_state', message: 'x', details: { needs_home: true } }),
    ).toEqual({ blocker: null, needsHome: true, nothingLeft: false });
    expect(
      jobContinueRefusal({ code: 'invalid_state', message: 'x', details: { nothing_left: true } }),
    ).toEqual({ blocker: null, needsHome: false, nothingLeft: true });
  });

  it('reads details from a JSON string error', () => {
    expect(
      jobContinueRefusal(JSON.stringify({ details: { blocker: 'position_mismatch' } })),
    ).toMatchObject({ blocker: 'position_mismatch' });
  });

  it('returns empty refusal for unrelated errors', () => {
    const none = { blocker: null, needsHome: false, nothingLeft: false };
    expect(jobContinueRefusal('boom')).toEqual(none);
    expect(jobContinueRefusal(new Error('boom'))).toEqual(none);
    expect(jobContinueRefusal(null)).toEqual(none);
    expect(jobContinueRefusal({ details: { blocker: 'not_a_blocker' } })).toEqual(none);
  });
});
