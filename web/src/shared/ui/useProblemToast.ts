import { useNavigate } from 'react-router';
import { problemFix, type FixContext } from '../api/problemFixes';
import { useToast } from './Toast';

// Shows a failed action as a danger toast, with the button to the fix of a known problem.
export function useProblemToast() {
  const toast = useToast();
  const navigate = useNavigate();
  return (message: string, error: unknown, context?: FixContext) => {
    const fix = problemFix(error, context);
    toast({
      message,
      tone: 'danger',
      ...(fix
        ? {
            action: {
              label: fix.label,
              onAction: () => {
                void navigate(fix.to);
              },
            },
          }
        : {}),
    });
  };
}
