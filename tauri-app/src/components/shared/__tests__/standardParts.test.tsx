import '@testing-library/jest-dom/vitest';
import { describe, it, expect, vi } from 'vitest';
import { act, render, screen, fireEvent } from '@testing-library/react';
import { Button } from '../Button';
import { Section, Panel } from '../Panel';
import { Field, useFieldControl } from '../Field';
import { SegmentedControl } from '../SegmentedControl';
import { EmptyState } from '../EmptyState';
import { Readout } from '../Readout';
import { DialogButton, DialogNotice } from '../DialogPrimitives';
import { createRef } from 'react';

describe('standard parts', () => {
  it('Button: passes a ref to the button element', () => {
    const ref = createRef<HTMLButtonElement>();
    render(<Button ref={ref}>Open</Button>);
    expect(ref.current).toBe(screen.getByRole('button', { name: 'Open' }));
  });
  it('Button: primary is the only solid accent tone', () => {
    render(<><Button tone="primary">Start</Button><Button tone="tint">Go</Button></>);
    expect(screen.getByRole('button', { name: 'Start' }).className).toContain('bg-bb-accent');
    expect(screen.getByRole('button', { name: 'Go' }).className).not.toMatch(/(^|\s)bg-bb-accent(\s|$)/);
  });
  it('Button: a disabled primary keeps a muted recessed fill and edge so it never vanishes', () => {
    render(<Button tone="primary" size="hero" disabled>Start</Button>);
    const button = screen.getByRole('button', { name: 'Start' });
    expect(button).toBeDisabled();
    const cls = button.className;
    expect(cls).toContain('disabled:bg-bb-track');
    expect(cls).toContain('disabled:text-bb-text-soft');
    expect(cls).toContain('disabled:shadow-[inset_0_0_0_1px_rgb(var(--bb-control-border))]');
    expect(cls).toContain('disabled:cursor-not-allowed');
    // One disabled look per tone, so the generic surface fill cannot fight the muted fill.
    expect(cls).not.toContain('disabled:bg-bb-surface');
    expect(cls).not.toContain('disabled:shadow-none');
    expect(cls).not.toContain('disabled:text-bb-text-disabled');
  });
  it('Button: a disabled outlined tone keeps a recessed fill and an inset edge', () => {
    // bg-bb-surface equals the panel colour in both themes, so it would erase the shape.
    const tones = ['default', 'tint', 'danger', 'caution', 'cautionSolid'] as const;
    render(<>{tones.map((tone) => <Button key={tone} tone={tone} disabled>{tone}</Button>)}</>);
    for (const tone of tones) {
      const cls = screen.getByRole('button', { name: tone }).className;
      expect(cls, tone).toContain('disabled:bg-bb-track/50');
      expect(cls, tone).toContain('disabled:text-bb-text-disabled');
      expect(cls, tone).toContain('disabled:shadow-[inset_0_0_0_1px_rgb(var(--bb-border))]');
      expect(cls, tone).not.toContain('disabled:bg-bb-surface');
      expect(cls, tone).not.toContain('disabled:shadow-none');
    }
  });
  it('Button: a disabled quiet button stays shapeless, as it is when enabled', () => {
    render(<Button tone="quiet" disabled>quiet</Button>);
    const cls = screen.getByRole('button', { name: 'quiet' }).className;
    expect(cls).toContain('disabled:text-bb-text-disabled');
    expect(cls).toContain('disabled:shadow-none');
    expect(cls).not.toContain('disabled:bg-bb-track');
    expect(cls).not.toMatch(/disabled:shadow-\[inset/);
  });
  it('Button: caution is amber text with an amber edge on the raised background', () => {
    render(<><Button tone="caution">Hold to Fire</Button><Button>Plain</Button></>);
    const cls = screen.getByRole('button', { name: 'Hold to Fire' }).className;
    expect(cls).toContain('bg-bb-surface-2');
    expect(cls).toContain('text-bb-warning');
    expect(cls).toContain('shadow-[inset_0_0_0_1px_rgb(var(--bb-warning)/0.55)]');
    expect(cls).toContain('hover:bg-bb-warning/10');
    expect(cls).not.toMatch(/bb-error|bb-accent/);
    expect(screen.getByRole('button', { name: 'Plain' }).className).not.toContain('bb-warning');
  });
  it('Button: cautionSolid is a solid amber fill with the on-warning text', () => {
    render(<Button tone="cautionSolid" size="hero">Resume</Button>);
    const cls = screen.getByRole('button', { name: 'Resume' }).className;
    expect(cls).toContain('bg-bb-warning');
    expect(cls).toContain('text-bb-on-warning');
    expect(cls).toContain('hover:bg-bb-warning-hover');
    expect(cls).not.toMatch(/bb-error|bb-accent|bb-success/);
  });
  it('Button: danger is a red outline, never a solid red fill', () => {
    render(<Button tone="danger">Stop</Button>);
    const cls = screen.getByRole('button', { name: 'Stop' }).className;
    expect(cls).toContain('text-bb-error-fg');
    expect(cls).toContain('shadow-[inset_0_0_0_1px_rgb(var(--bb-error)/0.55)]');
    expect(cls).not.toMatch(/(^|\s)bg-bb-error(\s|$)/);
  });
  it('Button: busy disables and announces', () => {
    const onClick = vi.fn();
    render(<Button busy onClick={onClick}>Save</Button>);
    const b = screen.getByRole('button', { name: 'Save' });
    expect(b).toBeDisabled();
    expect(b).toHaveAttribute('aria-busy', 'true');
    fireEvent.click(b);
    expect(onClick).not.toHaveBeenCalled();
  });
  it('Button: never clips a long label', () => {
    render(<Button fill>Zur Referenz-XY zurück</Button>);
    const cls = screen.getByRole('button').className;
    expect(cls).toContain('whitespace-nowrap');
    expect(cls).toContain('min-w-max');
    expect(cls).not.toContain('truncate');
  });
  it('Button: wrap lets a long label take more lines instead of overflowing a narrow card', () => {
    render(<><Button fill wrap>Проверить остановку во время 12-секундной паузы</Button><Button>Plain</Button></>);
    const wrapped = screen.getByRole('button', { name: /Проверить/ }).className;
    expect(wrapped).toContain('whitespace-normal');
    expect(wrapped).toContain('min-h-bb-control');
    expect(wrapped).not.toContain('whitespace-nowrap');
    expect(wrapped).not.toContain('min-w-max');
    expect(wrapped).not.toMatch(/(^|\s)h-bb-control(\s|$)/);
    const plain = screen.getByRole('button', { name: 'Plain' }).className;
    expect(plain).toContain('whitespace-nowrap');
    expect(plain).toMatch(/(^|\s)h-bb-control(\s|$)/);
  });
  it('Button: defaults to type=button and fires onClick', () => {
    const onClick = vi.fn();
    render(<Button onClick={onClick}>Go</Button>);
    const b = screen.getByRole('button', { name: 'Go' });
    expect(b).toHaveAttribute('type', 'button');
    fireEvent.click(b);
    expect(onClick).toHaveBeenCalledTimes(1);
  });
  it('Section: bottomSection and hint render, and are absent by default', () => {
    const { container, rerender } = render(<Section title="Jog"><p>x</p></Section>);
    expect(container.querySelector('[data-bottom-section]')).toBeNull();
    rerender(<Section title="Jog" bottomSection="jog" hint="Hold to repeat"><p>x</p></Section>);
    expect(container.querySelector('[data-bottom-section="jog"]')).not.toBeNull();
    expect(screen.getByText('Hold to repeat')).toBeInTheDocument();
  });
  it('Section: headingLevel 5 draws the title as an h5 for a section nested in another, h4 by default', () => {
    const { rerender } = render(<Section title="Spacing"><p>x</p></Section>);
    expect(screen.getByRole('heading', { name: 'Spacing', level: 4 })).toBeInTheDocument();
    rerender(<Section title="Spacing" headingLevel={5}><p>x</p></Section>);
    const h5 = screen.getByRole('heading', { name: 'Spacing', level: 5 });
    expect(h5.className).toBe('m-0 text-label font-medium text-bb-text-muted');
    rerender(<Section title="Spacing" headingLevel={5} icon={<svg />}><p>x</p></Section>);
    expect(screen.getByRole('heading', { name: 'Spacing', level: 5 })).toBeInTheDocument();
    rerender(<Section title="Spacing" headingLevel={5} expanded onToggleExpanded={() => {}}><p>x</p></Section>);
    expect(screen.getByRole('heading', { name: 'Spacing', level: 5 })).toBeInTheDocument();
  });
  it('Section: testId marks the section, and is absent by default', () => {
    const { container, rerender } = render(<Section title="Arrange"><p>x</p></Section>);
    expect(container.querySelector('[data-testid]')).toBeNull();
    rerender(<Section title="Arrange" testId="arrange"><p>x</p></Section>);
    expect(screen.getByTestId('arrange')).toHaveTextContent('Arrange');
  });
  it('Section: onToggleExpanded makes the title a collapse button; an icon is dim and adds nothing to the name', () => {
    const onToggle = vi.fn();
    const { rerender } = render(<Section title="Tabs" icon={<svg data-testid="sec-icon" />} expanded onToggleExpanded={onToggle}><p>body</p></Section>);
    const toggle = screen.getByRole('button', { name: 'Tabs' });
    expect(toggle).toHaveAttribute('aria-expanded', 'true');
    expect(toggle.closest('h4')).not.toBeNull();
    expect(screen.getByTestId('sec-icon').parentElement).toHaveClass('text-bb-text-dim');
    fireEvent.click(toggle);
    expect(onToggle).toHaveBeenCalledTimes(1);
    rerender(<Section title="Tabs" expanded={false} onToggleExpanded={onToggle}><p>body</p></Section>);
    expect(screen.getByRole('button', { name: 'Tabs' })).toHaveAttribute('aria-expanded', 'false');
    expect(screen.queryByText('body')).toBeNull();
    const ref = { current: null as HTMLDivElement | null };
    rerender(<Section title="Plain" ref={ref} testId="plain"><p>body</p></Section>);
    expect(ref.current).toBe(screen.getByTestId('plain'));
    expect(screen.queryByRole('button')).toBeNull();
    expect(screen.getByText('body')).toBeInTheDocument();
  });
  it('Section: headerTestId marks the heading row, and is absent by default', () => {
    const { container, rerender } = render(<Section title="Text" actions={<button type="button">Edit</button>}><p>x</p></Section>);
    expect(container.querySelector('[data-testid]')).toBeNull();
    rerender(<Section title="Text" headerTestId="text-header" actions={<button type="button">Edit</button>}><p>body</p></Section>);
    const header = screen.getByTestId('text-header');
    expect(header).toHaveTextContent('TextEdit');
    expect(header).not.toHaveTextContent('body');
  });
  it('Section: heading is sentence case, not transformed', () => {
    render(<Section title="Go to position"><p>x</p></Section>);
    expect(screen.getByText('Go to position').className).not.toContain('uppercase');
  });
  it('Panel: renders title, actions and children', () => {
    render(<Panel title="Laser" actions={<span>act</span>}><p>body</p></Panel>);
    expect(screen.getByText('Laser')).toBeInTheDocument();
    expect(screen.getByText('act')).toBeInTheDocument();
    expect(screen.getByText('body')).toBeInTheDocument();
  });
  it('Field: label names the control and the error is tied to it', () => {
    render(<Field label="Speed" hint="mm/s" error="Too fast"><input /></Field>);
    const input = screen.getByLabelText('Speed');
    const alert = screen.getByRole('alert');
    expect(alert).toHaveTextContent('Too fast');
    expect(input).toHaveAttribute('aria-invalid', 'true');
    expect(input.getAttribute('aria-describedby')).toContain(alert.id);
  });
  it('Field: no error means no aria-invalid', () => {
    render(<Field label="Speed"><input /></Field>);
    expect(screen.getByLabelText('Speed')).not.toHaveAttribute('aria-invalid');
  });
  it('Field: a custom control gets the wiring through useFieldControl', () => {
    function Custom() {
      const f = useFieldControl();
      return <div><input {...f} /><span>mm</span></div>;
    }
    render(<Field label="Width" error="Bad"><Custom /></Field>);
    const input = screen.getByLabelText('Width');
    expect(input).toHaveAttribute('aria-invalid', 'true');
    expect(input.getAttribute('aria-describedby')).toContain(screen.getByRole('alert').id);
  });
  it('Field: useFieldControl is null outside a Field', () => {
    let seen: unknown = 'unset';
    function Probe() { seen = useFieldControl(); return null; }
    render(<Probe />);
    expect(seen).toBeNull();
  });
  it('Field: a child with its own id keeps it and the label points at it', () => {
    render(<Field label="Speed"><input id="mine" /></Field>);
    const input = screen.getByLabelText('Speed');
    expect(input.id).toBe('mine');
  });
  it('SegmentedControl: is a radio group that moves with arrow keys', () => {
    const onChange = vi.fn();
    render(<SegmentedControl label="Step" value="1" onChange={onChange} options={[{ value: '0.1', label: '0.1' }, { value: '1', label: '1' }, { value: '10', label: '10' }]} />);
    expect(screen.getByRole('radiogroup', { name: 'Step' })).toBeInTheDocument();
    screen.getByRole('radio', { name: '1' }).focus();
    fireEvent.keyDown(screen.getByRole('radio', { name: '1' }), { key: 'ArrowRight' });
    expect(onChange).toHaveBeenCalledWith('10');
  });
  it('SegmentedControl: wraps with ArrowLeft, and Home/End jump', () => {
    const onChange = vi.fn();
    const options = [{ value: 'a', label: 'A' }, { value: 'b', label: 'B' }, { value: 'c', label: 'C' }];
    render(<SegmentedControl label="L" value="a" onChange={onChange} options={options} />);
    const a = screen.getByRole('radio', { name: 'A' });
    fireEvent.keyDown(a, { key: 'ArrowLeft' });
    expect(onChange).toHaveBeenLastCalledWith('c');
    fireEvent.keyDown(a, { key: 'End' });
    expect(onChange).toHaveBeenLastCalledWith('c');
    fireEvent.keyDown(screen.getByRole('radio', { name: 'C' }), { key: 'Home' });
    expect(onChange).toHaveBeenLastCalledWith('a');
  });
  it('SegmentedControl: size sm is 22 px tall; the default keeps the control height', () => {
    const options = [{ value: 'a', label: 'A' }, { value: 'b', label: 'B' }];
    const { unmount } = render(<SegmentedControl label="Small" size="sm" value="a" onChange={vi.fn()} options={options} />);
    expect(screen.getByRole('radiogroup', { name: 'Small' })).toHaveClass('h-[22px]');
    expect(screen.getByRole('radiogroup', { name: 'Small' })).not.toHaveClass('h-bb-control');
    expect(screen.getByRole('radio', { name: 'A' })).toHaveClass('text-hint');
    unmount();
    render(<SegmentedControl label="Default" value="a" onChange={vi.fn()} options={options} />);
    expect(screen.getByRole('radiogroup', { name: 'Default' })).toHaveClass('h-bb-control');
    expect(screen.getByRole('radio', { name: 'A' })).toHaveClass('text-label');
  });
  it('SegmentedControl: testId names an option for tests; options without one have none', () => {
    render(<SegmentedControl label="Mode" value="a" onChange={vi.fn()} options={[{ value: 'a', label: 'A', testId: 'mode-a' }, { value: 'b', label: 'B' }]} />);
    expect(screen.getByRole('radio', { name: 'A' })).toHaveAttribute('data-testid', 'mode-a');
    expect(screen.getByRole('radio', { name: 'B' })).not.toHaveAttribute('data-testid');
  });
  it('SegmentedControl: ariaLabel names an icon option and shows as its tooltip; plain options are unchanged', () => {
    vi.useFakeTimers();
    try {
      render(<SegmentedControl label="Align" value="l" onChange={vi.fn()} options={[{ value: 'l', label: <svg />, ariaLabel: 'Left' }, { value: 'r', label: 'R' }]} />);
      const left = screen.getByRole('radio', { name: 'Left' });
      expect(left).toHaveAttribute('aria-label', 'Left');
      expect(screen.getByRole('radio', { name: 'R' })).not.toHaveAttribute('aria-label');
      fireEvent.mouseEnter(left);
      act(() => { vi.advanceTimersByTime(500); });
      expect(screen.getByRole('tooltip')).toHaveTextContent('Left');
    } finally {
      vi.useRealTimers();
    }
  });
  it('SegmentedControl: keys it handles stay inside; other keys reach window shortcuts', () => {
    const windowKeys = vi.fn();
    window.addEventListener('keydown', windowKeys);
    try {
      render(<SegmentedControl label="L" value="a" onChange={vi.fn()} options={[{ value: 'a', label: 'A' }, { value: 'b', label: 'B' }]} />);
      const a = screen.getByRole('radio', { name: 'A' });
      for (const key of ['ArrowRight', 'ArrowLeft', 'ArrowUp', 'ArrowDown', 'Home', 'End']) fireEvent.keyDown(a, { key });
      expect(windowKeys).not.toHaveBeenCalled();
      fireEvent.keyDown(a, { key: 'a' });
      expect(windowKeys).toHaveBeenCalledTimes(1);
    } finally {
      window.removeEventListener('keydown', windowKeys);
    }
  });
  it('SegmentedControl: disabled blocks changes', () => {
    const onChange = vi.fn();
    render(<SegmentedControl label="L" value="a" disabled onChange={onChange} options={[{ value: 'a', label: 'A' }, { value: 'b', label: 'B' }]} />);
    const b = screen.getByRole('radio', { name: 'B' });
    expect(b).toBeDisabled();
    fireEvent.click(b);
    expect(onChange).not.toHaveBeenCalled();
  });
  it('SegmentedControl: segments are at least as wide as their content', () => {
    render(<SegmentedControl label="L" value="a" onChange={() => {}} options={[{ value: 'a', label: 'Zur Referenz zurück' }, { value: 'b', label: 'B' }]} />);
    expect(screen.getByRole('radiogroup').className).toContain('max-content');
    expect(screen.getByRole('radio', { name: 'B' }).className).toContain('whitespace-nowrap');
  });
  it('SegmentedControl: the active segment is raised above the track and idle segments hover visibly in both themes', () => {
    render(<SegmentedControl label="L" value="a" onChange={() => {}} options={[{ value: 'a', label: 'A' }, { value: 'b', label: 'B' }]} />);
    const active = screen.getByRole('radio', { name: 'A' }).className.split(/\s+/);
    const idle = screen.getByRole('radio', { name: 'B' }).className.split(/\s+/);
    // bb-surface-3 and bb-hover equal the light track colour, so neither may paint a segment.
    expect(active).toContain('bg-bb-raised');
    expect(active).not.toContain('bg-bb-surface-3');
    expect(idle).toContain('hover:bg-bb-raised/50');
    expect(idle).toContain('hover:text-bb-text');
    expect(idle).not.toContain('hover:bg-bb-hover');
  });
  it('Readout: values use tabular numerals in the UI font, not the monospace font', () => {
    render(<Readout items={[{ label: 'X', value: '12.5' }]} />);
    const value = screen.getByText('12.5').className.split(/\s+/);
    expect(value).toContain('tabular-nums');
    expect(value).not.toContain('font-mono');
  });
  it('Button: busy shows the progress cursor', () => {
    render(<Button busy>Save</Button>);
    const cls = screen.getByRole('button').className;
    expect(cls).toContain('disabled:cursor-progress');
    expect(cls).not.toContain('disabled:cursor-not-allowed');
  });
  it('Readout: duplicate labels do not collide', () => {
    render(<Readout items={[{ label: 'X', value: '1' }, { label: 'X', value: '2' }]} />);
    expect(screen.getByText('1')).toBeInTheDocument();
    expect(screen.getByText('2')).toBeInTheDocument();
  });
  it('EmptyState: shows the action', () => {
    render(<EmptyState title="No camera found" hint="Plug one in, then rescan." action={<Button>Rescan</Button>} />);
    expect(screen.getByRole('button', { name: 'Rescan' })).toBeInTheDocument();
  });
  it('Readout: labels each value', () => {
    render(<Readout items={[{ label: 'X', value: '120.00' }, { label: 'Y', value: '85.50' }]} />);
    expect(screen.getByText('120.00')).toBeInTheDocument();
  });
  it('DialogNotice: status by default, alert on request, and no live region with role none', () => {
    render(<>
      <DialogNotice>Saved</DialogNotice>
      <DialogNotice role="alert">Failed</DialogNotice>
      <DialogNotice tone="success" role="none">Good alignment</DialogNotice>
    </>);
    expect(screen.getByRole('status')).toHaveTextContent('Saved');
    expect(screen.getByRole('alert')).toHaveTextContent('Failed');
    const summary = screen.getByText('Good alignment').closest('div.border')!;
    expect(summary).not.toHaveAttribute('role');
    expect(summary.className).toContain('bg-bb-success-bg');
  });

  it('DialogButton: hands an optional ref to its button', () => {
    const ref = createRef<HTMLButtonElement>();
    render(<DialogButton ref={ref}>Done</DialogButton>);
    expect(ref.current).toBe(screen.getByRole('button', { name: 'Done' }));
  });
});
