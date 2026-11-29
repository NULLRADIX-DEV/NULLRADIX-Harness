//! The planned tickets of the dispatcher overview, grouped into steps by their dependencies.

use std::collections::{HashMap, HashSet, VecDeque};

/// A planned ticket as the overview sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedTicket {
    pub key: String,
    /// Planned tickets this one waits for, directly or for their merge.
    pub waits_on: Vec<String>,
    /// The dispatcher would take it now or as soon as a place is free.
    pub ready: bool,
}

/// Tickets whose prerequisites all lie in earlier steps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanStep {
    /// One-based.
    pub number: u32,
    /// At least one ticket of the step is ready.
    pub next: bool,
    /// In the order the tickets came in.
    pub keys: Vec<String>,
}

#[derive(Clone, Copy)]
enum Mark {
    Open,
    Done(usize),
}

/// Prerequisites by position; keys outside the list do not count.
fn edges(tickets: &[PlannedTicket]) -> Vec<Vec<usize>> {
    let position: HashMap<&str, usize> = tickets
        .iter()
        .enumerate()
        .map(|(index, ticket)| (ticket.key.as_str(), index))
        .collect();
    tickets
        .iter()
        .map(|ticket| {
            ticket
                .waits_on
                .iter()
                .filter_map(|key| position.get(key.as_str()).copied())
                .collect()
        })
        .collect()
}

/// Longest chain of prerequisites below each ticket; a cycle keeps its tickets early.
fn depths(deps: &[Vec<usize>]) -> Vec<usize> {
    let mut marks: Vec<Option<Mark>> = vec![None; deps.len()];
    for root in 0..deps.len() {
        if marks[root].is_some() {
            continue;
        }
        marks[root] = Some(Mark::Open);
        let mut stack = vec![(root, 0_usize)];
        while let Some(top) = stack.last_mut() {
            let node = top.0;
            if let Some(&dep) = deps[node].get(top.1) {
                top.1 += 1;
                if marks[dep].is_none() {
                    marks[dep] = Some(Mark::Open);
                    stack.push((dep, 0));
                }
                continue;
            }
            let depth = deps[node]
                .iter()
                .map(|dep| match marks[*dep] {
                    Some(Mark::Done(depth)) => depth + 1,
                    _ => 1,
                })
                .max()
                .unwrap_or(0);
            marks[node] = Some(Mark::Done(depth));
            stack.pop();
        }
    }
    marks
        .into_iter()
        .map(|mark| match mark {
            Some(Mark::Done(depth)) => depth,
            _ => 0,
        })
        .collect()
}

/// Groups the tickets into steps; the order inside a step stays as given.
#[must_use]
pub fn plan_steps(tickets: &[PlannedTicket]) -> Vec<PlanStep> {
    let depths = depths(&edges(tickets));
    let mut levels: Vec<(bool, Vec<String>)> = Vec::new();
    for (ticket, depth) in tickets.iter().zip(depths) {
        if levels.len() <= depth {
            levels.resize_with(depth + 1, || (false, Vec::new()));
        }
        let level = &mut levels[depth];
        level.0 |= ticket.ready;
        level.1.push(ticket.key.clone());
    }
    levels
        .into_iter()
        .filter(|(_, keys)| !keys.is_empty())
        .zip(1_u32..)
        .map(|((next, keys), number)| PlanStep { number, next, keys })
        .collect()
}

/// How many planned tickets wait for the ticket, also through others.
#[must_use]
pub fn unlocks(key: &str, tickets: &[PlannedTicket]) -> usize {
    let mut dependents: HashMap<&str, Vec<&str>> = HashMap::new();
    for ticket in tickets {
        for dep in &ticket.waits_on {
            dependents
                .entry(dep.as_str())
                .or_default()
                .push(ticket.key.as_str());
        }
    }
    let mut freed: HashSet<&str> = HashSet::new();
    let mut queue = VecDeque::from([key]);
    while let Some(current) = queue.pop_front() {
        for dependent in dependents.get(current).into_iter().flatten() {
            if *dependent != key && freed.insert(dependent) {
                queue.push_back(dependent);
            }
        }
    }
    freed.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ticket(key: &str, waits_on: &[&str], ready: bool) -> PlannedTicket {
        PlannedTicket {
            key: key.to_owned(),
            waits_on: waits_on.iter().map(|key| (*key).to_owned()).collect(),
            ready,
        }
    }

    fn keys(steps: &[PlanStep]) -> Vec<(u32, bool, Vec<&str>)> {
        steps
            .iter()
            .map(|step| {
                (
                    step.number,
                    step.next,
                    step.keys.iter().map(String::as_str).collect(),
                )
            })
            .collect()
    }

    #[test]
    fn tickets_fall_into_the_step_after_their_last_prerequisite() {
        let tickets = [
            ticket("A-3", &["A-2"], false),
            ticket("A-1", &[], true),
            ticket("A-2", &["A-1"], false),
            ticket("A-4", &["A-1", "A-3"], false),
            ticket("A-5", &[], false),
        ];
        assert_eq!(
            keys(&plan_steps(&tickets)),
            vec![
                (1, true, vec!["A-1", "A-5"]),
                (2, false, vec!["A-2"]),
                (3, false, vec!["A-3"]),
                (4, false, vec!["A-4"]),
            ]
        );
    }

    #[test]
    fn prerequisites_outside_the_list_do_not_count() {
        let tickets = [ticket("A-2", &["B-9"], false), ticket("A-1", &[], false)];
        assert_eq!(
            keys(&plan_steps(&tickets)),
            vec![(1, false, vec!["A-2", "A-1"])]
        );
        assert_eq!(plan_steps(&[]), Vec::<PlanStep>::new());
    }

    #[test]
    fn a_cycle_ends_and_keeps_its_tickets_early() {
        let tickets = [
            ticket("A-1", &["A-2"], false),
            ticket("A-2", &["A-1"], false),
            ticket("A-3", &["A-3"], true),
        ];
        let steps = plan_steps(&tickets);
        let total: usize = steps.iter().map(|step| step.keys.len()).sum();
        assert_eq!(total, 3);
        assert!(steps.len() <= 3);
        assert_eq!(steps.first().map(|step| step.number), Some(1));
    }

    #[test]
    fn a_long_chain_needs_no_recursion() {
        let tickets: Vec<PlannedTicket> = (0..20_000)
            .map(|n| PlannedTicket {
                key: format!("A-{n}"),
                waits_on: if n == 0 {
                    Vec::new()
                } else {
                    vec![format!("A-{}", n - 1)]
                },
                ready: n == 0,
            })
            .collect();
        let steps = plan_steps(&tickets);
        assert_eq!(steps.len(), 20_000);
        assert_eq!(unlocks("A-0", &tickets), 19_999);
    }

    #[test]
    fn unlocks_counts_direct_and_indirect_waiters_once() {
        let tickets = [
            ticket("A-2", &["A-1"], false),
            ticket("A-3", &["A-1", "A-2"], false),
            ticket("A-4", &["A-3"], false),
            ticket("A-5", &[], false),
            ticket("A-6", &["A-6", "A-1"], false),
        ];
        assert_eq!(unlocks("A-1", &tickets), 4);
        assert_eq!(unlocks("A-3", &tickets), 1);
        assert_eq!(unlocks("A-5", &tickets), 0);
        assert_eq!(unlocks("Z-1", &tickets), 0);
    }
}
