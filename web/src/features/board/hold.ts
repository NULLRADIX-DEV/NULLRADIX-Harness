import type { ActiveWork } from '../runs/activeWork';

// Only a run holds a ticket on the board; an interactive session does not freeze its card.
export function holdOf(work: ActiveWork | undefined): ActiveWork | undefined {
  return work?.source === 'run' ? work : undefined;
}

// Why a held ticket is not moved with others.
export function holdReason(work: ActiveWork): string {
  return `held by run "${work.label}"`;
}

// What a held card says to a person who tries to move it.
export function holdingRun(work: ActiveWork, key: string): string {
  return `Run "${work.label}" holds ${key}; it cannot be dragged until that has ended`;
}
