import type { FC } from 'react';
import { useTranslation } from 'react-i18next';
import type { Notification, NotificationType } from '../../stores/notificationStore';
import { MACHINE_PROFILES_OPEN_EVENT, openFeedbackReport } from '../../feedbackEvents';
import { useUiStore } from '../../stores/uiStore';
import { CircleCheck, CircleX, Info, TriangleAlert } from '../../icons';
import type { IconProps, IconWeight } from '../../icons/makeIcon';

/** Status colour: the leading bar and the icon. */
const STATUS: Record<NotificationType, { bar: string; icon: string }> = {
  success: { bar: 'bg-bb-state-ready', icon: 'text-bb-state-ready' },
  error: { bar: 'bg-bb-error', icon: 'text-bb-error-fg' },
  warning: { bar: 'bg-bb-warning', icon: 'text-bb-warning' },
  info: { bar: 'bg-bb-info-border', icon: 'text-bb-info-fg' },
};

const ICONS: Record<NotificationType, FC<IconProps>> = {
  success: CircleCheck,
  error: CircleX,
  warning: TriangleAlert,
  info: Info,
};

const STATUS_ICON_WEIGHT: IconWeight = 'fill';

const ACTION_CLASS =
  'shrink-0 rounded-bb-control px-2 py-0.5 text-hint font-medium text-bb-text-soft shadow-[inset_0_0_0_1px_rgb(var(--bb-button-border))] transition-colors hover:bg-bb-hover hover:text-bb-text';

export function Toast({
  notification,
  onDismiss,
}: {
  notification: Notification;
  onDismiss: (id: string) => void;
}) {
  const { t } = useTranslation();
  const isConnectionError =
    notification.type === 'error' &&
    /\b(connect|connection|serial|port|grbl|baud|usb)\b/i.test(notification.message);

  const StatusIcon = ICONS[notification.type];

  return (
    <div
      className="relative flex max-w-sm items-start gap-2.5 overflow-hidden rounded-[10px] bg-bb-surface-elevated py-2.5 pl-3.5 pr-3 text-xs text-bb-text shadow-bb-popover"
      role="alert"
    >
      <span aria-hidden="true" className={`absolute inset-y-0 left-0 w-[3px] ${STATUS[notification.type].bar}`} />
      <StatusIcon size={16} weight={STATUS_ICON_WEIGHT} aria-hidden={true} className={`mt-px shrink-0 ${STATUS[notification.type].icon}`} />
      <span className="flex-1 break-words">{notification.message}</span>
      {notification.actionLabel && notification.onAction ? (
        <button
          onClick={() => {
            notification.onAction?.();
            onDismiss(notification.id);
          }}
          className={ACTION_CLASS}
        >
          {notification.actionLabel}
        </button>
      ) : notification.type === 'error' && notification.message === t('errors.no_active_machine_profile') ? (
        <button
          onClick={() => {
            window.dispatchEvent(new Event(MACHINE_PROFILES_OPEN_EVENT));
            onDismiss(notification.id);
          }}
          className={ACTION_CLASS}
        >
          {t('dialog.machine_profile.title')}
        </button>
      ) : null}
      {notification.type === 'error' && notification.reportable !== false ? (
        <button
          onClick={() => {
            openFeedbackReport({
              kind: 'bug',
              title: t('notifications.error_report_title'),
              description: notification.message,
              sourceContext: {
                ...notification.feedbackContext,
                source: 'error_toast',
                error_message: notification.message,
                feature: notification.feedbackContext?.feature ?? 'toast',
                correlation_ts: new Date(notification.createdAt).toISOString(),
              },
            });
            onDismiss(notification.id);
          }}
          className={ACTION_CLASS}
        >
          {t('notifications.report')}
        </button>
      ) : null}
      {isConnectionError ? (
        <button
          onClick={() => {
            useUiStore.getState().showPanel('connection_diagnostics');
            onDismiss(notification.id);
          }}
          className={ACTION_CLASS}
        >
          {t('notifications.open_diagnostics')}
        </button>
      ) : null}
      <button
        onClick={() => onDismiss(notification.id)}
        className="ml-1 shrink-0 text-xs leading-none text-bb-text-muted transition-colors hover:text-bb-text"
        aria-label={t('notifications.dismiss')}
      >
        &times;
      </button>
    </div>
  );
}
