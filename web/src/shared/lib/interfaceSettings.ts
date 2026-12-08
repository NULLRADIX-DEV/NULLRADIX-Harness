import {
  queryOptions,
  useMutation,
  useQuery,
  useQueryClient,
  type QueryClient,
} from '@tanstack/react-query';
import { useCallback, useState } from 'react';
import { api, type components } from '../api/client';
import { unwrap } from '../api/errors';
import type { ChangeRegistry } from '../live/registry';

export type InterfaceSettings = components['schemas']['InterfaceSettingsDto'];
export type Density = InterfaceSettings['density'];
export type FontScale = InterfaceSettings['fontScale'];
export type SetupStep = InterfaceSettings['setupSkipped'][number];
export type FoldedColumn = InterfaceSettings['foldedColumns'][string][number];

// The fields a patch may set; a field left out stays as it is.
export type InterfacePatch = Partial<Omit<InterfaceSettings, 'saved'>>;

export const DENSITIES = ['comfortable', 'compact'] as const satisfies readonly Density[];
export const FONT_SCALES = ['small', 'default', 'large'] as const satisfies readonly FontScale[];
const DONE_GROUPINGS = ['time', 'spec'] as const;
const RAIL_HOVERS = ['liquid', 'icons'] as const;
export const SETUP_STEPS = [
  'account',
  'plugin',
  'board',
  'repository',
  'theme',
] as const satisfies readonly SetupStep[];
const COLUMNS = [
  'backlog',
  'waiting',
  'in-planning',
  'planned',
  'in-progress',
  'blocked',
  'done',
  'not-needed',
] as const satisfies readonly FoldedColumn[];

export const INTERFACE_DEFAULTS: InterfaceSettings = {
  density: 'comfortable',
  fontScale: 'default',
  hideNotNeeded: false,
  hideInPlanning: false,
  doneGrouping: 'time',
  doneArchiveDays: 0,
  railHover: 'liquid',
  claudeUsage: false,
  setupDismissed: false,
  setupSkipped: [],
  pluginPromptDismissed: false,
  foldedColumns: {},
  saved: false,
};

export const interfaceKeys = { all: ['interface-settings'] as const };

// The limits reading of the accounts; it follows the Claude usage switch.
export const USAGE_READING_KEY = ['accounts', 'usage'] as const;

// Another tab or window saving a setting refreshes the answer.
export const interfaceLive: ChangeRegistry = {
  setting: [interfaceKeys.all],
};

// The last answer, so density and font scale apply before the first answer arrives.
export const INTERFACE_CACHE_KEY = 'nullradix-interface-cache';

function choice<T extends string>(raw: unknown, values: readonly T[], fallback: T): T {
  return values.find((value) => value === raw) ?? fallback;
}

function flag(raw: unknown): boolean {
  return raw === true;
}

// Known step ids, each once, in the stored order.
function stepsOf(raw: unknown): SetupStep[] {
  if (!Array.isArray(raw)) return [];
  const steps: SetupStep[] = [];
  for (const item of raw as unknown[]) {
    const step = SETUP_STEPS.find((known) => known === item);
    if (step !== undefined && !steps.includes(step)) steps.push(step);
  }
  return steps;
}

function foldedOf(raw: unknown): InterfaceSettings['foldedColumns'] {
  if (typeof raw !== 'object' || raw === null || Array.isArray(raw)) return {};
  const folded: Record<string, FoldedColumn[]> = {};
  for (const [board, list] of Object.entries(raw)) {
    if (!Array.isArray(list)) continue;
    const columns = (list as unknown[]).filter((item): item is FoldedColumn =>
      COLUMNS.some((column) => column === item),
    );
    folded[board] = columns;
  }
  return folded;
}

// Reads a stored answer; every field that is not valid reads as its default.
export function normalizeSettings(raw: unknown): InterfaceSettings {
  const map: Record<string, unknown> =
    typeof raw === 'object' && raw !== null ? (raw as Record<string, unknown>) : {};
  const days = map['doneArchiveDays'];
  return {
    density: choice(map['density'], DENSITIES, INTERFACE_DEFAULTS.density),
    fontScale: choice(map['fontScale'], FONT_SCALES, INTERFACE_DEFAULTS.fontScale),
    hideNotNeeded: flag(map['hideNotNeeded']),
    hideInPlanning: flag(map['hideInPlanning']),
    doneGrouping: choice(map['doneGrouping'], DONE_GROUPINGS, INTERFACE_DEFAULTS.doneGrouping),
    doneArchiveDays:
      typeof days === 'number' && Number.isInteger(days) && days >= 0 && days <= 365 ? days : 0,
    railHover: choice(map['railHover'], RAIL_HOVERS, INTERFACE_DEFAULTS.railHover),
    claudeUsage: flag(map['claudeUsage']),
    setupDismissed: flag(map['setupDismissed']),
    setupSkipped: stepsOf(map['setupSkipped']),
    pluginPromptDismissed: flag(map['pluginPromptDismissed']),
    foldedColumns: foldedOf(map['foldedColumns']),
    saved: flag(map['saved']),
  };
}

// Where the density and the text size lived in this browser before the daemon kept them.
export const DENSITY_KEY = 'nullradix-density';
export const FONT_SCALE_KEY = 'nullradix-font-scale';

function readKey(key: string): string | null {
  try {
    return window.localStorage.getItem(key);
  } catch {
    return null;
  }
}

// Before the first answer of the daemon has been cached, the old browser values show instead.
function readLegacySettings(): InterfaceSettings | undefined {
  const density = DENSITIES.find((value) => value === readKey(DENSITY_KEY));
  const fontScale = FONT_SCALES.find((value) => value === readKey(FONT_SCALE_KEY));
  if (!density && !fontScale) return undefined;
  return {
    ...INTERFACE_DEFAULTS,
    density: density ?? INTERFACE_DEFAULTS.density,
    fontScale: fontScale ?? INTERFACE_DEFAULTS.fontScale,
  };
}

export function readCachedSettings(): InterfaceSettings | undefined {
  try {
    const raw = window.localStorage.getItem(INTERFACE_CACHE_KEY);
    return raw === null ? readLegacySettings() : normalizeSettings(JSON.parse(raw));
  } catch {
    return undefined;
  }
}

function writeCachedSettings(settings: InterfaceSettings): void {
  try {
    window.localStorage.setItem(INTERFACE_CACHE_KEY, JSON.stringify(settings));
  } catch {
    // nothing to keep it in
  }
}

// The settings after the patch; the boards named in the folded columns replace their lists.
export function applyPatch(settings: InterfaceSettings, patch: InterfacePatch): InterfaceSettings {
  return {
    ...settings,
    ...patch,
    foldedColumns: { ...settings.foldedColumns, ...patch.foldedColumns },
  };
}

// Puts back what a failed patch changed, leaving fields of later patches alone.
function revertPatch(
  current: InterfaceSettings,
  before: InterfaceSettings,
  patch: InterfacePatch,
): InterfaceSettings {
  const reverted: InterfaceSettings = { ...current };
  const fields = reverted as unknown as Record<string, unknown>;
  const earlier = before as unknown as Record<string, unknown>;
  for (const field of Object.keys(patch)) {
    if (field !== 'foldedColumns') fields[field] = earlier[field];
  }
  const named = Object.keys(patch.foldedColumns ?? {});
  const folded: Record<string, FoldedColumn[]> = {};
  for (const [board, list] of Object.entries(current.foldedColumns)) {
    if (!named.includes(board)) folded[board] = list;
  }
  for (const board of named) {
    const list = before.foldedColumns[board];
    if (list !== undefined) folded[board] = list;
  }
  reverted.foldedColumns = folded;
  return reverted;
}

// How many patches each client has sent and not yet seen answered.
const saving = new WeakMap<QueryClient, number>();

function savingCount(client: QueryClient): number {
  return saving.get(client) ?? 0;
}

// Whether a patch of this client is still on its way to the daemon.
export function hasPendingPatch(client: QueryClient): boolean {
  return savingCount(client) > 0;
}

export function interfaceQuery() {
  return queryOptions({
    queryKey: interfaceKeys.all,
    queryFn: async ({ client }) => {
      const settings = unwrap(await api.GET('/api/v1/settings/interface'));
      // an answer without a patch still on its way would undo it; the last patch asks again
      const shown = client.getQueryData<InterfaceSettings>(interfaceKeys.all);
      if (savingCount(client) > 0 && shown) return shown;
      writeCachedSettings(settings);
      return settings;
    },
  });
}

// The settings with defaults filled in; the last answer shows until the daemon answers.
export function useInterfaceSettings(): InterfaceSettings {
  const [cached] = useState(readCachedSettings);
  const query = useQuery(interfaceQuery());
  return query.data ?? cached ?? INTERFACE_DEFAULTS;
}

interface Saving {
  patch: InterfacePatch;
  // what was shown before the patch, to put back what the daemon refused
  before: InterfaceSettings;
}

// Saves a patch at once on screen and on the daemon; a refusal puts the fields back.
export function useUpdateInterface() {
  const queryClient = useQueryClient();
  const { mutateAsync } = useMutation({
    // one patch at a time, in the order they were made
    scope: { id: 'interface-settings' },
    mutationFn: async ({ patch }: Saving) =>
      unwrap(await api.PATCH('/api/v1/settings/interface', { body: patch })),
    onSuccess: (_saved, { patch }) => {
      if (patch.claudeUsage !== undefined) {
        void queryClient.invalidateQueries({ queryKey: USAGE_READING_KEY });
      }
    },
    onError: (_error, { patch, before }) => {
      queryClient.setQueryData<InterfaceSettings>(interfaceKeys.all, (current) => {
        const reverted = revertPatch(current ?? before, before, patch);
        writeCachedSettings(reverted);
        return reverted;
      });
    },
    // the last patch of a burst asks again, so the answer never lacks a patch still waiting
    onSettled: () => {
      const left = savingCount(queryClient) - 1;
      saving.set(queryClient, left);
      if (left === 0) void queryClient.invalidateQueries({ queryKey: interfaceKeys.all });
    },
  });
  return useCallback(
    (
      patch: InterfacePatch,
      options?: { onSuccess?: () => void; onError?: (error: Error) => void },
    ) => {
      // on screen before anything else, so the next patch of a burst builds on this one
      void queryClient.cancelQueries({ queryKey: interfaceKeys.all }, { revert: false });
      const before =
        queryClient.getQueryData<InterfaceSettings>(interfaceKeys.all) ??
        readCachedSettings() ??
        INTERFACE_DEFAULTS;
      const next = applyPatch(before, patch);
      queryClient.setQueryData(interfaceKeys.all, next);
      writeCachedSettings(next);
      saving.set(queryClient, savingCount(queryClient) + 1);
      // every call hears its own answer, however many patches follow it
      mutateAsync({ patch, before }).then(
        () => {
          options?.onSuccess?.();
        },
        (error: unknown) => {
          options?.onError?.(error instanceof Error ? error : new Error(String(error)));
        },
      );
    },
    [queryClient, mutateAsync],
  );
}
