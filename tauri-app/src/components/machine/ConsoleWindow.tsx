import { ToolButton } from '../shared/ToolButton';
import { Trash2 } from '../../icons';
import React from 'react';
import { useTranslation } from 'react-i18next';
import { useConsoleStore } from '../../stores/consoleStore';
import { usePanelHost } from '../../panels';
import { Button } from '../shared/Button';
import { TextInput } from '../shared/TextInput';

export function ConsoleWindow(): React.ReactElement {
  const { t } = useTranslation();
  const { orientation } = usePanelHost();
  const wide = orientation === 'wide';
  const { entries, sendCommand, refreshLog, clearLog, historyUp, historyDown } =
    useConsoleStore();
  const logRef = React.useRef<HTMLDivElement>(null);
  // Smart autoscroll: only follow new entries while the user is already at
  // (or within ~8px of) the bottom; preserve their position otherwise.
  const stickToBottomRef = React.useRef(true);
  const [value, setValue] = React.useState('');

  React.useEffect(() => {
    void refreshLog();
    const interval = window.setInterval(() => {
      void refreshLog();
    }, 500);
    return () => window.clearInterval(interval);
  }, [refreshLog]);

  React.useEffect(() => {
    const el = logRef.current;
    if (el && stickToBottomRef.current) el.scrollTop = el.scrollHeight;
  }, [entries]);

  function handleScroll(): void {
    const el = logRef.current;
    if (!el) return;
    stickToBottomRef.current = el.scrollHeight - el.scrollTop - el.clientHeight <= 8;
  }

  async function handleSubmit() {
    const sent = await sendCommand(value);
    if (sent) {
      setValue('');
    }
  }

  function handleKeyDown(e: React.KeyboardEvent<HTMLInputElement>): void {
    if (e.key === 'Enter') {
      void handleSubmit();
    } else if (e.key === 'ArrowUp') {
      const prev = historyUp();
      if (prev) setValue(prev);
    } else if (e.key === 'ArrowDown') {
      const next = historyDown();
      setValue(next);
    }
  }

  const logEntries = entries ?? [];
  const placeholder = t('panels.machine.console.gcode_placeholder');

  return (
    <div className={wide ? 'flex h-full min-h-0 flex-col gap-1.5 p-2' : 'flex flex-1 flex-col gap-1.5 p-2'}>
      <div
        ref={logRef}
        onScroll={handleScroll}
        data-testid="console-log"
        // Grows to fill the panel; a zero basis keeps long logs scrolling inside instead of stretching it.
        className={`${wide ? 'min-h-0' : 'min-h-[10rem]'} flex-[1_1_0px] select-text space-y-0.5 overflow-y-auto rounded-bb-control bg-bb-track p-1.5 font-mono text-label shadow-[inset_0_0_0_1px_rgb(var(--bb-button-border))]`}
      >
        {logEntries.length === 0 && (
          <div className="flex h-full items-center justify-center text-center font-sans text-hint text-bb-text-muted">
            {t('panels.console.empty')}
          </div>
        )}
        {logEntries.map((entry, i) => (
          <div
            key={i}
            // backend ConsoleEntry has no is_error field — derive
            // error styling from the payload content (GRBL error responses
            // start with "error:" / "ALARM:").
            className={
              /^(error|alarm)[:\s]/i.test(entry.content) ? 'text-bb-error-fg' : 'text-bb-text'
            }
          >
            <span className="text-bb-text-muted">{entry.timestamp}</span>{' '}
            <span>{entry.direction === 'sent' ? '→' : '←'}</span>{' '}
            {entry.content}
          </div>
        ))}
      </div>
      <div className="flex gap-1.5">
        <TextInput
          labelHidden
          label={placeholder}
          placeholder={placeholder}
          inputWidthClassName="min-w-0 flex-1 font-mono"
          value={value}
          onChange={setValue}
          onKeyDown={handleKeyDown}
        />
        <Button tone="primary" onClick={() => { void handleSubmit(); }}>
          {t('panels.machine.console.send')}
        </Button>
        <ToolButton label={t('panels.machine.console.clear')} icon={<Trash2 size={16} aria-hidden />}
          tone="quiet" onClick={() => { void clearLog(); }} />
      </div>
    </div>
  );
}
