import '@testing-library/jest-dom/vitest';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { useState } from 'react';
import { JobOriginPicker } from '../JobOriginPicker';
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
const LABELS = { group: 'Job Origin', anchors: ANCHORS };

function Harness({ initial, onChange, disabled }: { initial: AnchorPoint; onChange?: (v: AnchorPoint) => void; disabled?: boolean }) {
  const [value, setValue] = useState<AnchorPoint>(initial);
  return (
    <JobOriginPicker
      value={value}
      disabled={disabled}
      labels={LABELS}
      onChange={(next) => {
        setValue(next);
        onChange?.(next);
      }}
    />
  );
}

const radio = (name: string) => screen.getByRole('radio', { name });

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

describe('JobOriginPicker', () => {
  it('is a radio group named Job Origin with nine radios named by their anchor', () => {
    render(<Harness initial="center" />);
    expect(screen.getByRole('radiogroup', { name: 'Job Origin' })).toBeInTheDocument();
    expect(screen.getAllByRole('radio')).toHaveLength(9);
    for (const name of Object.values(ANCHORS)) {
      expect(radio(name)).toBeInTheDocument();
      expect(radio(name)).toHaveTextContent('');
    }
    expect(radio('Center')).toHaveAttribute('aria-checked', 'true');
    expect(radio('Top left')).toHaveAttribute('aria-checked', 'false');
  });

  it('draws a 10px accent dot on the selected anchor and 4px dots on the rest', () => {
    render(<Harness initial="bottom_right" />);
    const selectedDot = radio('Bottom right').querySelector('span');
    const otherDot = radio('Top left').querySelector('span');
    expect(selectedDot?.className).toContain('h-2.5');
    expect(selectedDot?.className).toContain('bg-bb-accent');
    expect(otherDot?.className).toContain('h-1');
    expect(otherDot?.className).not.toContain('bg-bb-accent');
  });

  it('selects an anchor on click', () => {
    const onChange = vi.fn();
    render(<Harness initial="top_left" onChange={onChange} />);
    fireEvent.click(radio('Bottom center'));
    expect(onChange).toHaveBeenCalledWith('bottom_center');
    expect(radio('Bottom center')).toHaveAttribute('aria-checked', 'true');
  });

  it('keeps only the checked radio in the tab order', () => {
    render(<Harness initial="center_right" />);
    const tabbable = screen.getAllByRole('radio').filter((el) => el.tabIndex === 0);
    expect(tabbable).toEqual([radio('Center right')]);
  });

  it('moves focus and selection with the arrow keys and does not wrap', () => {
    const onChange = vi.fn();
    render(<Harness initial="center" onChange={onChange} />);
    act(() => radio('Center').focus());
    fireEvent.keyDown(radio('Center'), { key: 'ArrowUp' });
    expect(onChange).toHaveBeenLastCalledWith('top_center');
    expect(radio('Top center')).toHaveFocus();
    fireEvent.keyDown(radio('Top center'), { key: 'ArrowLeft' });
    expect(onChange).toHaveBeenLastCalledWith('top_left');
    expect(radio('Top left')).toHaveFocus();
    // At the top left corner, Up and Left go nowhere.
    onChange.mockClear();
    fireEvent.keyDown(radio('Top left'), { key: 'ArrowUp' });
    fireEvent.keyDown(radio('Top left'), { key: 'ArrowLeft' });
    expect(onChange).not.toHaveBeenCalled();
    expect(radio('Top left')).toHaveFocus();
    fireEvent.keyDown(radio('Top left'), { key: 'ArrowDown' });
    fireEvent.keyDown(radio('Center left'), { key: 'ArrowDown' });
    fireEvent.keyDown(radio('Bottom left'), { key: 'ArrowRight' });
    fireEvent.keyDown(radio('Bottom center'), { key: 'ArrowRight' });
    expect(radio('Bottom right')).toHaveAttribute('aria-checked', 'true');
    expect(radio('Bottom right')).toHaveFocus();
    onChange.mockClear();
    fireEvent.keyDown(radio('Bottom right'), { key: 'ArrowRight' });
    fireEvent.keyDown(radio('Bottom right'), { key: 'ArrowDown' });
    expect(onChange).not.toHaveBeenCalled();
  });

  it('shows the anchor name as a tooltip on keyboard focus', () => {
    render(<Harness initial="center" />);
    act(() => radio('Top right').focus());
    expect(screen.getByRole('tooltip')).toHaveTextContent('Top right');
  });

  it('disables every radio and ignores clicks when disabled', () => {
    const onChange = vi.fn();
    render(<Harness initial="center" disabled onChange={onChange} />);
    for (const el of screen.getAllByRole('radio')) expect(el).toBeDisabled();
    fireEvent.click(radio('Bottom right'));
    expect(onChange).not.toHaveBeenCalled();
    expect(radio('Center')).toHaveAttribute('aria-checked', 'true');
    expect(screen.getByRole('radiogroup', { name: 'Job Origin' })).toHaveAttribute('aria-disabled', 'true');
  });
});
