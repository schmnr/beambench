import { agentPrintModes, agentPrintAppearances } from '../../commands/dialogControl';
import { draftControls } from '../../commands/dialogControl';
import { useState } from 'react';
import { createPortal } from 'react-dom';
import { useTranslation } from 'react-i18next';
import { FileText, Printer } from '../../icons';
import { printService, type PrintAppearance, type PrintMode } from '../../services/printService';
import { wrapBackendError } from '../../i18n/errors';
import { MovableResizableDialogFrame } from '../shared/MovableResizableDialogFrame';
import { SegmentedControl } from '../shared/SegmentedControl';
import {
  DIALOG_TONE,
  DialogButton,
  DialogFooter,
  DialogNotice,
  DialogSection,
} from '../shared/DialogPrimitives';

const BLACK_MODE: PrintMode = 'black';
const COLOR_MODE: PrintMode = 'color';
const OPERATION_APPEARANCE: PrintAppearance = 'operation';
const OUTLINE_APPEARANCE: PrintAppearance = 'outline';

function ChoiceGroup<T extends string>({
  label,
  value,
  options,
  onChange,
}: {
  label: string;
  value: T;
  options: ReadonlyArray<{ value: T; label: string }>;
  onChange: (value: T) => void;
}) {
  return (
    <div className="space-y-1.5">
      <div aria-hidden="true" className="text-label text-bb-text-muted">{label}</div>
      <SegmentedControl
        label={label}
        value={value}
        onChange={onChange}
        options={options.map((option) => ({ ...option, testId: `print-option-${option.value}` }))}
      />
    </div>
  );
}

export function PrintDialog({ onClose }: { onClose: () => void }) {
  const { t } = useTranslation();
  const [mode, setMode] = useState<PrintMode>(BLACK_MODE);
  const [appearance, setAppearance] = useState<PrintAppearance>(OPERATION_APPEARANCE);
  const [printing, setPrinting] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const print = async () => {
    try {
      setPrinting(true);
      setError(null);
      await printService.printProject(mode, appearance);
      onClose();
    } catch (printError) {
      setError(wrapBackendError(String(printError)));
    } finally {
      setPrinting(false);
    }
  };

  return createPortal(
    <MovableResizableDialogFrame
      agentControls={draftControls({ mode, appearance }, { mode: setMode, appearance: setAppearance }, printing ? undefined : print, { mode: agentPrintModes, appearance: agentPrintAppearances })}
      title={t('dialog.print.title')}
      titleId="print-dialog-title"
      testId="print-dialog"
      initialWidth={430}
      initialHeight={400}
      minWidth={390}
      minHeight={360}
      onRequestClose={onClose}
      closeDisabled={printing}
      closeOnBackdropClick={!printing}
      footer={(
        <DialogFooter>
          <DialogButton tone={DIALOG_TONE.secondary} disabled={printing} onClick={onClose}>
            {t('common.cancel')}
          </DialogButton>
          <DialogButton tone={DIALOG_TONE.primary} icon={<Printer size={13} />} disabled={printing} onClick={() => { void print(); }}>
            {printing ? t('dialog.print.preparing') : t('dialog.print.print')}
          </DialogButton>
        </DialogFooter>
      )}
    >
      <div className="min-h-0 flex-1 overflow-y-auto bg-bb-bg/20 p-4">
        <DialogSection
          icon={<FileText size={14} />}
          title={t('dialog.print.output')}
          description={t('dialog.print.description')}
        >
          <div className="space-y-4">
            {error && <DialogNotice tone={DIALOG_TONE.error} role="alert">{error}</DialogNotice>}
            <ChoiceGroup
              label={t('dialog.print.color')}
              value={mode}
              onChange={setMode}
              options={[
                { value: BLACK_MODE, label: t('dialog.print.black') },
                { value: COLOR_MODE, label: t('dialog.print.layer_colors') },
              ]}
            />
            <ChoiceGroup
              label={t('dialog.print.appearance')}
              value={appearance}
              onChange={setAppearance}
              options={[
                { value: OPERATION_APPEARANCE, label: t('dialog.print.by_operation') },
                { value: OUTLINE_APPEARANCE, label: t('dialog.print.outlines') },
              ]}
            />
          </div>
        </DialogSection>
      </div>
    </MovableResizableDialogFrame>,
    document.body,
  );
}
