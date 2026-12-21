import { useState } from 'react';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it } from 'vitest';
import {
  HardwareVerificationChecklist,
  VERIFICATION_CHECKS,
  countRecordedVerificationChecks,
  createInitialVerificationChecklistState,
  formatVerificationChecklistReport,
  hasVerificationChecklistInput,
  type HardwareVerificationChecklistState,
} from '../HardwareVerificationChecklist';

afterEach(() => {
  cleanup();
});

function ControlledChecklist({
  initial = createInitialVerificationChecklistState(),
  onReport,
}: {
  initial?: HardwareVerificationChecklistState;
  onReport?: (state: HardwareVerificationChecklistState) => void;
}) {
  const [state, setState] = useState<HardwareVerificationChecklistState>(initial);
  return (
    <HardwareVerificationChecklist
      value={state}
      onChange={(next) => {
        setState(next);
        onReport?.(next);
      }}
    />
  );
}

describe('hardwareVerificationChecklist helpers', () => {
  it('defaults all five checks to not_run with hasVerificationChecklistInput=false', () => {
    const initial = createInitialVerificationChecklistState();
    expect(VERIFICATION_CHECKS.map((c) => c.id)).toEqual([
      'connect_identity',
      'zero_power_frame',
      'low_power_test_mark',
      'pause_resume',
      'hardware_stop',
    ]);
    for (const check of VERIFICATION_CHECKS) {
      expect(initial.checks[check.id]).toEqual({ status: 'not_run', note: '' });
    }
    expect(initial.firmwareAndMods).toBe('');
    expect(countRecordedVerificationChecks(initial)).toBe(0);
    expect(hasVerificationChecklistInput(initial)).toBe(false);
    expect(formatVerificationChecklistReport(initial, '')).toBe('');
    expect(formatVerificationChecklistReport(initial, 'Stock controller; connection passed, motion not tested.'))
      .toBe('Stock controller; connection passed, motion not tested.');
  });

  it('formats a deterministic structured checklist with firmware, statuses, per-check notes, and freeform notes', () => {
    const state = createInitialVerificationChecklistState();
    state.firmwareAndMods = '  Stock controller, GRBL 1.1h + air assist  ';
    state.checks.connect_identity = { status: 'pass', note: 'USB serial 115200' };
    state.checks.zero_power_frame = { status: 'fail', note: 'Y axis moved\ninverted' };
    state.checks.low_power_test_mark = { status: 'not_run', note: '' };
    state.checks.pause_resume = { status: 'na', note: 'Controller does not expose pause' };
    state.checks.hardware_stop = { status: 'pass', note: '' };

    expect(hasVerificationChecklistInput(state)).toBe(true);
    expect(countRecordedVerificationChecks(state)).toBe(4);

    expect(formatVerificationChecklistReport(state, '  Tested on 3mm birch plywood.  ')).toBe([
      '## Hardware Verification Checklist',
      'Firmware / modifications: Stock controller, GRBL 1.1h + air assist',
      '- [PASS] Connect & identity / status (connect_identity): USB serial 115200',
      '- [FAIL] Zero-power jog & frame (zero_power_frame): Y axis moved inverted',
      '- [NOT_RUN] Low-power test mark (low_power_test_mark)',
      '- [N/A] Pause & resume (pause_resume): Controller does not expose pause',
      '- [PASS] Hardware Stop / Cancel (hardware_stop)',
      '',
      'Tested on 3mm birch plywood.',
    ].join('\n'));
  });

  it('treats firmware-only input as checklist input without emitting empty freeform padding', () => {
    const state = createInitialVerificationChecklistState();
    state.firmwareAndMods = 'FluidNC 3.7.17';

    expect(hasVerificationChecklistInput(state)).toBe(true);
    expect(countRecordedVerificationChecks(state)).toBe(0);
    expect(formatVerificationChecklistReport(state)).toBe([
      '## Hardware Verification Checklist',
      'Firmware / modifications: FluidNC 3.7.17',
      '- [NOT_RUN] Connect & identity / status (connect_identity)',
      '- [NOT_RUN] Zero-power jog & frame (zero_power_frame)',
      '- [NOT_RUN] Low-power test mark (low_power_test_mark)',
      '- [NOT_RUN] Pause & resume (pause_resume)',
      '- [NOT_RUN] Hardware Stop / Cancel (hardware_stop)',
    ].join('\n'));
  });
});

describe('HardwareVerificationChecklist component', () => {
  it('renders all 5 checks defaulting to Not run with zero checkboxes', () => {
    render(<ControlledChecklist />);

    expect(screen.queryByRole('checkbox')).toBeNull();
    expect(screen.getByTestId('checklist-progress').textContent).toBe('0 / 5 checks recorded');
    expect(screen.getByTestId('checklist-safety-notice').textContent).toContain(
      'Follow normal laser safety precautions',
    );

    for (const check of VERIFICATION_CHECKS) {
      expect(screen.getByTestId(`checklist-${check.id}-not_run`).getAttribute('aria-pressed')).toBe('true');
      expect(screen.getByTestId(`checklist-${check.id}-pass`).getAttribute('aria-pressed')).toBe('false');
      expect(screen.getByTestId(`checklist-${check.id}-fail`).getAttribute('aria-pressed')).toBe('false');
      expect(screen.getByTestId(`checklist-${check.id}-na`).getAttribute('aria-pressed')).toBe('false');
    }
  });

  it('records statuses, reveals per-check notes for Fail and N/A, and allows optional notes for Pass', () => {
    let latestState = createInitialVerificationChecklistState();
    render(<ControlledChecklist onReport={(next) => { latestState = next; }} />);

    fireEvent.change(screen.getByTestId('checklist-firmware-input'), {
      target: { value: 'GRBL 1.1h stock' },
    });

    fireEvent.click(screen.getByTestId('checklist-connect_identity-pass'));
    expect(screen.getByTestId('checklist-connect_identity-pass').getAttribute('aria-pressed')).toBe('true');
    expect(screen.getByTestId('checklist-progress').textContent).toBe('1 / 5 checks recorded');

    // Pass rows keep notes collapsed until requested.
    expect(screen.queryByTestId('checklist-note-connect_identity')).toBeNull();
    fireEvent.click(screen.getByTestId('checklist-add-note-connect_identity'));
    fireEvent.change(screen.getByTestId('checklist-note-connect_identity'), {
      target: { value: '115200 baud OK' },
    });

    // Fail and N/A automatically reveal the compact per-check note input.
    fireEvent.click(screen.getByTestId('checklist-zero_power_frame-fail'));
    fireEvent.change(screen.getByTestId('checklist-note-zero_power_frame'), {
      target: { value: 'Frame exceeded Y max' },
    });

    fireEvent.click(screen.getByTestId('checklist-pause_resume-na'));
    fireEvent.change(screen.getByTestId('checklist-note-pause_resume'), {
      target: { value: 'Not supported by controller' },
    });

    expect(screen.getByTestId('checklist-progress').textContent).toBe('3 / 5 checks recorded');
    expect(screen.queryByRole('checkbox')).toBeNull();

    expect(formatVerificationChecklistReport(latestState)).toBe([
      '## Hardware Verification Checklist',
      'Firmware / modifications: GRBL 1.1h stock',
      '- [PASS] Connect & identity / status (connect_identity): 115200 baud OK',
      '- [FAIL] Zero-power jog & frame (zero_power_frame): Frame exceeded Y max',
      '- [NOT_RUN] Low-power test mark (low_power_test_mark)',
      '- [N/A] Pause & resume (pause_resume): Not supported by controller',
      '- [NOT_RUN] Hardware Stop / Cancel (hardware_stop)',
    ].join('\n'));
  });
});
