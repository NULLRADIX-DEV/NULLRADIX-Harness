// Texts of the template settings: shown there and found by the filter of the settings.
export const TEMPLATE_LABEL = 'Ticket templates';

export const TEMPLATE_NEW = 'New template';
export const TEMPLATE_RESTORE = 'Restore built-in templates';
export const TEMPLATE_PROJECT = 'Project';

export const TEMPLATE_FIELD = {
  name: 'Name',
  priority: 'Priority',
  labels: 'Labels',
  description: 'Description',
  acceptance: 'Acceptance',
} as const;

export const TEMPLATES_MAX = 20;
export const NAME_MAX = 60;
export const DESCRIPTION_MAX = 8000;
export const ACCEPTANCE_MAX = 4000;
export const LABELS_MAX = 20;

export const CONFLICT_MESSAGE = 'Changed meanwhile.';
