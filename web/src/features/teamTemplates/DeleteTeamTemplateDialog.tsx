import { useQuery } from '@tanstack/react-query';
import { isVersionConflict } from '../../shared/api/errors';
import { problemMessage } from '../../shared/api/problemMessage';
import { ConflictChoice } from '../../shared/ui/ConflictChoice';
import { FormError } from '../../shared/ui/FormError';
import { FormDialog } from '../settings/FormDialog';
import { CONFLICT_MESSAGE, PROBLEM_TEXT } from './labels';
import {
  teamTemplatesQuery,
  useDeleteTeamTemplate,
  type Scope,
  type TeamTemplate,
} from './queries';

// The question before a template goes; running teams keep their own copy.
export function DeleteTeamTemplateDialog({
  scope,
  template,
  onClose,
}: {
  scope: Scope;
  template: TeamTemplate;
  onClose: () => void;
}) {
  const remove = useDeleteTeamTemplate();
  const list = useQuery(teamTemplatesQuery(scope));
  const latest = list.data?.find((each) => each.id === template.id);
  return (
    <FormDialog
      title={`Delete ${template.name}`}
      hint="Teams that already run keep their own copy of the template."
      submitLabel="Delete"
      danger
      ready
      pending={remove.isPending}
      onSubmit={() => {
        remove.mutate({ id: template.id, version: template.version }, { onSuccess: onClose });
      }}
      onClose={onClose}
    >
      {isVersionConflict(remove.error) ? (
        <ConflictChoice
          label="Delete conflict"
          message={CONFLICT_MESSAGE}
          reloadLabel="Load current"
          busy={list.isFetching}
          loaded={latest?.version !== template.version}
          autoFocus
          onReload={() => {
            remove.reset();
            onClose();
          }}
        />
      ) : (
        <FormError
          message={problemMessage(remove.error, PROBLEM_TEXT, 'Could not delete the template.')}
        />
      )}
    </FormDialog>
  );
}
