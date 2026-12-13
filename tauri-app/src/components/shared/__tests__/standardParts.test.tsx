import '@testing-library/jest-dom/vitest';
import { describe, it, expect, vi } from 'vitest';
import { render, screen, fireEvent } from '@testing-library/react';
import { Button } from '../Button';
import { Section, Panel } from '../Panel';
import { Field } from '../Field';
import { SegmentedControl } from '../SegmentedControl';
import { EmptyState } from '../EmptyState';
import { Readout } from '../Readout';

describe('standard parts', () => {
  it('Button: primary is the only solid accent tone', () => {
    render(<><Button tone="primary">Start</Button><Button tone="tint">Go</Button></>);
    expect(screen.getByRole('button', { name: 'Start' }).className).toContain('bg-bb-accent');
    expect(screen.getByRole('button', { name: 'Go' }).className).not.toMatch(/(^|\s)bg-bb-accent(\s|$)/);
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
  it('Button: defaults to type=button and fires onClick', () => {
    const onClick = vi.fn();
    render(<Button onClick={onClick}>Go</Button>);
    const b = screen.getByRole('button', { name: 'Go' });
    expect(b).toHaveAttribute('type', 'button');
    fireEvent.click(b);
    expect(onClick).toHaveBeenCalledTimes(1);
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
  it('Field: ties the error to the control', () => {
    render(<Field label="Speed" error="Too fast"><input aria-label="Speed" /></Field>);
    expect(screen.getByRole('alert')).toHaveTextContent('Too fast');
  });
  it('SegmentedControl: is a radio group that moves with arrow keys', () => {
    const onChange = vi.fn();
    render(<SegmentedControl label="Step" value="1" onChange={onChange} options={[{ value: '0.1', label: '0.1' }, { value: '1', label: '1' }, { value: '10', label: '10' }]} />);
    expect(screen.getByRole('radiogroup', { name: 'Step' })).toBeInTheDocument();
    screen.getByRole('radio', { name: '1' }).focus();
    fireEvent.keyDown(screen.getByRole('radio', { name: '1' }), { key: 'ArrowRight' });
    expect(onChange).toHaveBeenCalledWith('10');
  });
  it('EmptyState: shows the action', () => {
    render(<EmptyState title="No camera found" hint="Plug one in, then rescan." action={<Button>Rescan</Button>} />);
    expect(screen.getByRole('button', { name: 'Rescan' })).toBeInTheDocument();
  });
  it('Readout: labels each value', () => {
    render(<Readout items={[{ label: 'X', value: '120.00' }, { label: 'Y', value: '85.50' }]} />);
    expect(screen.getByText('120.00')).toBeInTheDocument();
  });
});
