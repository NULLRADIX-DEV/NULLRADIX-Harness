import { useQuery } from '@tanstack/react-query';
import { useCallback, useState } from 'react';
import { problemMessage } from '../../shared/api/problemMessage';
import {
  interfaceQuery,
  useInterfaceSettings,
  useUpdateInterface,
  type InterfacePatch,
  type InterfaceSettings,
} from '../../shared/lib/interfaceSettings';

const FALLBACK = 'Could not save the setting.';

export interface InterfaceControls {
  settings: InterfaceSettings;
  // controls stay locked until the daemon has answered once
  ready: boolean;
  loadFailed: boolean;
  // saves at once on screen; a refusal puts the field back and says why
  save: (patch: InterfacePatch, onSaved?: () => void) => void;
  errorOf: (field: keyof InterfacePatch) => string | null;
}

// The interface settings for a settings page, with the refusal of each field.
export function useInterfaceControls(): InterfaceControls {
  const query = useQuery(interfaceQuery());
  const settings = useInterfaceSettings();
  const update = useUpdateInterface();
  const [errors, setErrors] = useState<Partial<Record<keyof InterfacePatch, string>>>({});
  const save = useCallback(
    (patch: InterfacePatch, onSaved?: () => void) => {
      const fields = Object.keys(patch) as (keyof InterfacePatch)[];
      setErrors((current) =>
        Object.fromEntries(
          Object.entries(current).filter(([field]) => !fields.some((f) => f === field)),
        ),
      );
      update(patch, {
        ...(onSaved && { onSuccess: onSaved }),
        onError: (error) => {
          const message = problemMessage(error, {}, FALLBACK) ?? FALLBACK;
          setErrors((current) => ({
            ...current,
            ...Object.fromEntries(fields.map((field) => [field, message])),
          }));
        },
      });
    },
    [update],
  );
  const errorOf = useCallback((field: keyof InterfacePatch) => errors[field] ?? null, [errors]);
  return {
    settings,
    ready: query.data !== undefined,
    loadFailed: query.isError && query.data === undefined,
    save,
    errorOf,
  };
}
