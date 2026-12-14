import '@testing-library/jest-dom/vitest';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { NinePointPicker } from '../NinePointPicker';
import type { AnchorPoint } from '../../../types/project';

const ANCHORS: Record<AnchorPoint, string> = {
  top_left: 'Top left',
  top_center: 'Top center',
  top_right: 'Top right',
  center_left: 'Center left',
  center: 'Center',
  center_right: 'Center right',
  bottom_left: 'Bottom left',
  bottom_center: 'Bottom center',
  bottom_right: 'Bottom right',
};
const LABELS = { group: 'Reference point', anchors: ANCHORS };

afterEach(cleanup);

describe('NinePointPicker', () => {
  it('compact: a bare grid of 6 px dots, the selected one in accent', () => {
    render(<NinePointPicker size="compact" value="top_left" onChange={vi.fn()} labels={LABELS} />);
    const group = screen.getByRole('radiogroup', { name: 'Reference point' });
    expect(group).not.toHaveClass('bg-bb-track');
    const selected = screen.getByRole('radio', { name: 'Top left' }).querySelector('span');
    const other = screen.getByRole('radio', { name: 'Center' }).querySelector('span');
    expect(selected).toHaveClass('h-1.5', 'w-1.5', 'bg-bb-accent');
    expect(other).toHaveClass('h-1.5', 'w-1.5', 'bg-bb-text-dim');
    expect(other).not.toHaveClass('bg-bb-accent');
  });

  it('compact: same values, roving tab stop and non-wrapping arrows as the boxed picker', () => {
    const onChange = vi.fn();
    render(<NinePointPicker size="compact" value="bottom_right" onChange={onChange} labels={LABELS} />);
    expect(screen.getAllByRole('radio').filter((r) => r.tabIndex === 0)).toEqual([screen.getByRole('radio', { name: 'Bottom right' })]);
    fireEvent.keyDown(screen.getByRole('radio', { name: 'Bottom right' }), { key: 'ArrowRight' });
    fireEvent.keyDown(screen.getByRole('radio', { name: 'Bottom right' }), { key: 'ArrowDown' });
    expect(onChange).not.toHaveBeenCalled();
    fireEvent.keyDown(screen.getByRole('radio', { name: 'Bottom right' }), { key: 'ArrowUp' });
    expect(onChange).toHaveBeenCalledWith('center_right');
    fireEvent.click(screen.getByRole('radio', { name: 'Top center' }));
    expect(onChange).toHaveBeenLastCalledWith('top_center');
  });

  it('arrow keys it handles, at the edges too, do not reach window shortcuts; other keys and chords do', () => {
    const appKeys = vi.fn();
    window.addEventListener('keydown', appKeys);
    try {
      render(<NinePointPicker value="top_left" onChange={vi.fn()} labels={LABELS} />);
      const dot = screen.getByRole('radio', { name: 'Top left' });
      for (const key of ['ArrowLeft', 'ArrowUp']) fireEvent.keyDown(dot, { key });
      fireEvent.keyDown(dot, { key: 'ArrowRight' });
      fireEvent.keyDown(screen.getByRole('radio', { name: 'Top center' }), { key: 'ArrowDown' });
      expect(appKeys).not.toHaveBeenCalled();
      fireEvent.keyDown(screen.getByRole('radio', { name: 'Center' }), { key: 'Delete' });
      fireEvent.keyDown(screen.getByRole('radio', { name: 'Center' }), { key: 's', ctrlKey: true });
      expect(appKeys).toHaveBeenCalledTimes(2);
    } finally {
      window.removeEventListener('keydown', appKeys);
    }
  });

  it('boxed is the default size (the Job Origin look)', () => {
    render(<NinePointPicker value="center" onChange={vi.fn()} labels={LABELS} />);
    expect(screen.getByRole('radiogroup', { name: 'Reference point' })).toHaveClass('bg-bb-track');
    expect(screen.getByRole('radio', { name: 'Center' }).querySelector('span')).toHaveClass('h-2.5');
  });
});
