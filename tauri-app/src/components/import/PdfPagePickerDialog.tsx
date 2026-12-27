import { draftControls, inRange } from '../../commands/dialogControl';
import { useEffect, useId, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { type PdfPageRequest, usePdfPagePickerStore } from '../../stores/pdfPagePickerStore';
import { DIALOG_TONE, DialogButton, DialogFooter, dialogControlClassName } from '../shared/DialogPrimitives';
import { Field } from '../shared/Field';
import { Tooltip } from '../shared/Tooltip';
import { MovableResizableDialogFrame } from '../shared/MovableResizableDialogFrame';

export function PdfPagePickerDialog() {
  const request = usePdfPagePickerStore((state) => state.request);
  return request ? <PdfPageForm key={request.id} request={request} /> : null;
}

function PdfPageForm({ request }: { request: PdfPageRequest }) {
  const { t } = useTranslation();
  const formId = useId();
  const [page, setPage] = useState<number>(NaN);
  const input = useRef<HTMLInputElement>(null);
  const validPage = Number.isInteger(page) && page >= 1 && page <= request.pageCount;
  const cancel = () => request.finish(null);

  useEffect(() => {
    input.current?.focus();
  }, []);

  return (
    <MovableResizableDialogFrame
      agentControls={draftControls(
        { page, pageCount: request.pageCount, filename: request.filename },
        { page: value => setPage(inRange(value, 1, request.pageCount, true)) },
        validPage ? () => request.finish(page) : undefined,
      )}
      title={t('import.pdf_page.title')}
      titleId="pdf-page-title"
      initialWidth={420}
      initialHeight={250}
      minWidth={320}
      minHeight={235}
      onRequestClose={cancel}
      footer={(
        <DialogFooter>
          <DialogButton onClick={cancel}>{t('common.cancel')}</DialogButton>
          <DialogButton tone={DIALOG_TONE.primary} type="submit" form={formId} disabled={!validPage}>
            {t('import.pdf_page.confirm')}
          </DialogButton>
        </DialogFooter>
      )}
    >
      <form
        id={formId}
        className="min-h-0 flex-1 space-y-4 overflow-y-auto px-[18px] py-4 text-label text-bb-text"
        onSubmit={(event) => {
          event.preventDefault();
          if (validPage) request.finish(page);
        }}
      >
        <Tooltip label={request.filename}>
          <p className="truncate font-medium" dir="auto">{request.filename}</p>
        </Tooltip>
        <Field label={t('import.pdf_page.number')} hint={t('import.pdf_page.range', { count: request.pageCount })}>
          {/* Starts empty and required, which the controlled NumberInput cannot express. */}
          <input ref={input} type="number" min={1} max={request.pageCount} step={1} required
            value={Number.isNaN(page) ? '' : page}
            className={`${dialogControlClassName} w-24 text-right tabular-nums`}
            onChange={(event) => setPage(event.currentTarget.valueAsNumber)}
          />
        </Field>
      </form>
    </MovableResizableDialogFrame>
  );
}
