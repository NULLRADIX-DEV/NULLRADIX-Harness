// The opt-in and opt-out label of the dispatcher, where a ticket keeps its Auto / Manual switch.
export interface AutoLabels {
  optInLabel: string | null;
  optOutLabel: string | null;
}

// With neither label configured every ticket is Auto and nothing can switch it off.
export function canSwitchAuto(opt: AutoLabels): boolean {
  return opt.optInLabel !== null || opt.optOutLabel !== null;
}

// Opted in and not opted out; labels match exactly, as in `is_auto` of the domain.
export function isAuto(labels: readonly string[], opt: AutoLabels): boolean {
  const optedOut = opt.optOutLabel !== null && labels.includes(opt.optOutLabel);
  const optInMissing = opt.optInLabel !== null && !labels.includes(opt.optInLabel);
  return !optedOut && !optInMissing;
}

// The labels that make a ticket Auto or Manual, the others kept in order; no opt-in: opt-out.
export function withAuto(labels: readonly string[], on: boolean, opt: AutoLabels): string[] {
  const { optInLabel, optOutLabel } = opt;
  const without = (drop: string | null) => labels.filter((label) => label !== drop);
  const added = (add: string | null, list: string[]) =>
    add === null || list.includes(add) ? list : [...list, add];
  if (on) return added(optInLabel, without(optOutLabel));
  return optInLabel === null ? added(optOutLabel, [...labels]) : without(optInLabel);
}
