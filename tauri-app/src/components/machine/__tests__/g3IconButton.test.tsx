import '@testing-library/jest-dom/vitest';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, render, screen } from '@testing-library/react';
import i18n from '../../../i18n';
import { G3FocusCard } from '../G3FocusCard';

vi.mock('../G3Autofocus', () => ({ G3Autofocus: () => null }));
vi.mock('../../../services/machineService', () => ({ machineService: {} }));

afterEach(cleanup);

describe('G3 focus card icon buttons', () => {
  it('are squares as wide as the control height without relying on aspect-ratio', () => {
    render(<G3FocusCard sources={[]} ready zAxisIndex={2} liftHalfMmPulses={100} />);
    for (const key of ['g3_read_lift', 'g3_lift_up', 'g3_lift_down']) {
      const classes = screen.getByRole('button', { name: i18n.t(`dialog.device_settings.${key}`) }).className.split(/\s+/);
      expect(classes, key).toContain('h-bb-control');
      expect(classes, key).toContain('w-bb-control');
      // The shared Button's side padding would make it wider than tall.
      expect(classes, key).toContain('!px-0');
      expect(classes, key).not.toContain('aspect-square');
    }
  });
});
