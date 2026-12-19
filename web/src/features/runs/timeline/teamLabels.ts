// Names of the roles and seats of a team as the screens show them.
const ROLE_NAMES: Readonly<Record<string, string>> = {
  orchestrator: 'Orchestrator',
  builder: 'Builder',
  reviewer: 'Reviewer',
};

function roleName(role: string): string {
  return ROLE_NAMES[role] ?? role;
}

// A role, or one seat of it counted from 1; the orchestrator has one seat.
export function seatLabel(role: string, slot?: number | null): string {
  if (slot === null || slot === undefined || role === 'orchestrator') return roleName(role);
  return `${roleName(role)} ${String(slot + 1)}`;
}
