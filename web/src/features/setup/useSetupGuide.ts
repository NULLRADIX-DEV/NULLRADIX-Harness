import { useQuery } from '@tanstack/react-query';
import { interfaceQuery, useInterfaceSettings } from '../../shared/lib/interfaceSettings';
import { useSetupSteps } from './steps';

export interface SetupGuideStatus {
  // the guide is not dismissed and has steps to do
  visible: boolean;
  // the steps neither done nor skipped
  open: number;
}

// What the sidebar shows of the guide; it reads nothing until it knows the guide is not hidden.
export function useSetupGuide(): SetupGuideStatus {
  const { setupDismissed } = useInterfaceSettings();
  const answered = useQuery(interfaceQuery()).isSuccess;
  const { open } = useSetupSteps({ enabled: answered && !setupDismissed });
  return { visible: !setupDismissed && open > 0, open };
}
