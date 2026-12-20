import '@testing-library/jest-dom/vitest';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, render, screen } from '@testing-library/react';
import i18n from '../../../i18n';
import { BslFocusCard } from '../BslFocusCard';

vi.mock('../BslAutofocus', () => ({ BslAutofocus: () => null }));
vi.mock('../../../services/machineService', () => ({ machineService: {} }));

afterEach(cleanup);

describe('Focus card icon buttons', () => {
  it('are squares as wide as the control height without relying on aspect-ratio', () => {
    render(<BslFocusCard sources={[]} ready zAxisIndex={1} liftHalfMmPulses={-3200} />);
    for (const key of ['bsl_read_lift', 'bsl_lift_up', 'bsl_lift_down']) {
      const classes = screen.getByRole('button', { name: i18n.t(`dialog.device_settings.${key}`) }).className.split(/\s+/);
      expect(classes, key).toContain('h-bb-control');
      expect(classes, key).toContain('w-bb-control');
      // The shared Button's side padding would make it wider than tall.
      expect(classes, key).toContain('!px-0');
      expect(classes, key).not.toContain('aspect-square');
    }
  });
});
