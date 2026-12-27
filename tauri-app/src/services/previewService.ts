import { invoke } from './invoke';
import { save } from '@tauri-apps/plugin-dialog';
import i18n from '../i18n';
import type { PreviewData } from '../types/preview';
import type { ExecutionPlan, PlanStats } from '../types/plan';
import type { SessionJobOptions } from '../types/jobOptions';
import { measureAsyncPerf } from './perfMarks';

export type OfflineMachineFileFormat = 'topwisdom_out' | 'trocen_ud5' | 'hpgl_plt';

export interface OfflineMachineFileExportResult {
  path: string;
  format: OfflineMachineFileFormat;
  bytes: number;
  layers: number;
  warnings: string[];
  experimental: boolean;
}

export interface RuidaRdExportResult {
  path: string;
  bytes: number;
  layers: number;
  /** Layers for a second tube were written for the laser's only one. */
  second_tube_ignored?: boolean;
}

const OFFLINE_FORMAT_DIALOG: Record<
  OfflineMachineFileFormat,
  { titleKey: string; filterKey: string; ext: string }
> = {
  trocen_ud5: {
    titleKey: 'file_dialogs.export_trocen_ud5_title',
    filterKey: 'file_dialogs.filter_trocen_ud5',
    ext: 'ud5',
  },
  topwisdom_out: {
    titleKey: 'file_dialogs.export_topwisdom_out_title',
    filterKey: 'file_dialogs.filter_topwisdom_out',
    ext: 'out',
  },
  hpgl_plt: {
    titleKey: 'file_dialogs.export_hpgl_plt_title',
    filterKey: 'file_dialogs.filter_hpgl_plt',
    ext: 'plt',
  },
};

export const previewService = {
  async generatePlan(jobOptions?: SessionJobOptions): Promise<ExecutionPlan> {
    return measureAsyncPerf('generate_plan', () =>
      invoke<ExecutionPlan>('generate_plan', { jobOptions })
    );
  },

  async getPlanStats(): Promise<PlanStats> {
    return invoke<PlanStats>('get_plan_stats');
  },

  async generatePreview(jobOptions?: SessionJobOptions): Promise<PreviewData> {
    return measureAsyncPerf('generate_preview', () =>
      invoke<PreviewData>('generate_preview', { jobOptions })
    );
  },

  async cancelPlanning(): Promise<void> {
    return invoke<void>('cancel_planning');
  },

  async exportGcode(jobOptions?: SessionJobOptions): Promise<string> {
    const selected = await save({
      title: i18n.t('file_dialogs.export_gcode_title'),
      defaultPath: 'output.gcode',
      filters: [{
        name: i18n.t('file_dialogs.filter_gcode'),
        extensions: ['gcode', 'nc', 'ngc'],
      }],
    });

    if (selected === null) {
      throw new Error('Export cancelled');
    }

    return invoke<string>('export_gcode', { path: selected, jobOptions });
  },

  async exportRuidaRd(jobOptions?: SessionJobOptions): Promise<RuidaRdExportResult> {
    const selected = await save({
      title: i18n.t('file_dialogs.export_ruida_rd_title'),
      defaultPath: 'output.rd',
      filters: [{
        name: i18n.t('file_dialogs.filter_ruida_rd'),
        extensions: ['rd'],
      }],
    });

    if (selected === null) {
      throw new Error('Export cancelled');
    }

    return invoke<RuidaRdExportResult>('export_ruida_rd', { path: selected, jobOptions });
  },

  async exportOfflineMachineFile(
    format: OfflineMachineFileFormat,
    path?: string,
    jobOptions?: SessionJobOptions,
  ): Promise<OfflineMachineFileExportResult> {
    let selected = path ?? null;
    if (selected === null) {
      const dialog = OFFLINE_FORMAT_DIALOG[format];
      selected = await save({
        title: i18n.t(dialog.titleKey),
        defaultPath: `output.${dialog.ext}`,
        filters: [{
          name: i18n.t(dialog.filterKey),
          extensions: [dialog.ext],
        }],
      });
      if (selected === null) {
        throw new Error('Export cancelled');
      }
    }
    return invoke<OfflineMachineFileExportResult>('export_offline_machine_file', {
      format,
      path: selected,
      jobOptions,
    });
  },

  // Optimization is part of the persisted project (`Project.optimization`);
  // mutate it through `projectService.setOptimization` and the corresponding
  // project-store action.
};
