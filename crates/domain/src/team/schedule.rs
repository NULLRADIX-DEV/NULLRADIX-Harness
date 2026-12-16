use super::state::TeamPartState;
use crate::areas_overlap;

/// What the scheduler knows of one part.
#[derive(Debug, Clone, Copy)]
pub struct SchedulePart<'a> {
    pub position: usize,
    pub state: TeamPartState,
    pub touches: &'a [String],
}

/// A part without touches clashes with everything, so it runs alone.
fn clash(one: &[String], other: &[String]) -> bool {
    one.is_empty() || other.is_empty() || areas_overlap(one, other)
}

/// Waiting parts to start now: a free place, no clash with building, built or chosen parts.
#[must_use]
pub fn parts_to_start(parts: &[SchedulePart<'_>], builders: usize) -> Vec<usize> {
    let mut busy: Vec<&[String]> = parts
        .iter()
        .filter(|part| matches!(part.state, TeamPartState::Building | TeamPartState::Built))
        .map(|part| part.touches)
        .collect();
    let building = parts
        .iter()
        .filter(|part| part.state == TeamPartState::Building)
        .count();
    let mut free = builders.saturating_sub(building);
    let mut waiting: Vec<&SchedulePart<'_>> = parts
        .iter()
        .filter(|part| part.state == TeamPartState::Waiting)
        .collect();
    waiting.sort_by_key(|part| part.position);
    let mut start = Vec::new();
    for part in waiting {
        if free == 0 {
            break;
        }
        if busy.iter().any(|touches| clash(touches, part.touches)) {
            continue;
        }
        free -= 1;
        busy.push(part.touches);
        start.push(part.position);
    }
    start
}

#[cfg(test)]
mod tests {
    use super::*;
    use TeamPartState::{Building, Built, Failed, Merged, Waiting};

    fn paths(touches: &[&str]) -> Vec<String> {
        touches.iter().map(|path| (*path).to_owned()).collect()
    }

    fn pick(spec: &[(TeamPartState, &[&str])], builders: usize) -> Vec<usize> {
        let owned: Vec<Vec<String>> = spec.iter().map(|(_, touches)| paths(touches)).collect();
        let parts: Vec<SchedulePart<'_>> = spec
            .iter()
            .zip(&owned)
            .enumerate()
            .map(|(position, ((state, _), touches))| SchedulePart {
                position,
                state: *state,
                touches,
            })
            .collect();
        parts_to_start(&parts, builders)
    }

    #[test]
    fn parts_that_do_not_overlap_start_together_up_to_the_builders() {
        let waiting: &[(TeamPartState, &[&str])] = &[
            (Waiting, &["src/a"]),
            (Waiting, &["src/b"]),
            (Waiting, &["src/c"]),
        ];
        assert_eq!(pick(waiting, 2), [0, 1]);
        assert_eq!(pick(waiting, 4), [0, 1, 2]);
        assert_eq!(pick(waiting, 0), Vec::<usize>::new());
    }

    #[test]
    fn overlapping_parts_are_never_scheduled_together() {
        let spec: &[(TeamPartState, &[&str])] = &[
            (Waiting, &["src/login"]),
            (Waiting, &["src/login/form.rs"]),
            (Waiting, &["docs"]),
        ];
        assert_eq!(pick(spec, 4), [0, 2]);
    }

    #[test]
    fn a_building_or_built_part_holds_back_what_overlaps_it() {
        let building: &[(TeamPartState, &[&str])] = &[
            (Building, &["src"]),
            (Waiting, &["src/a"]),
            (Waiting, &["web"]),
        ];
        assert_eq!(pick(building, 3), [2]);
        let built: &[(TeamPartState, &[&str])] = &[
            (Built, &["src"]),
            (Waiting, &["src/a"]),
            (Waiting, &["web"]),
        ];
        assert_eq!(pick(built, 3), [2]);
        let merged: &[(TeamPartState, &[&str])] = &[
            (Merged, &["src"]),
            (Failed, &["src"]),
            (Waiting, &["src/a"]),
        ];
        assert_eq!(pick(merged, 3), [2]);
    }

    #[test]
    fn building_parts_use_up_builder_places_but_built_ones_do_not() {
        let spec: &[(TeamPartState, &[&str])] = &[
            (Building, &["a"]),
            (Built, &["b"]),
            (Waiting, &["c"]),
            (Waiting, &["d"]),
        ];
        assert_eq!(pick(spec, 2), [2]);
        assert_eq!(pick(spec, 1), Vec::<usize>::new());
    }

    #[test]
    fn a_part_without_touches_runs_alone() {
        let first: &[(TeamPartState, &[&str])] =
            &[(Waiting, &[]), (Waiting, &["src/a"]), (Waiting, &["web"])];
        assert_eq!(pick(first, 4), [0]);
        let later: &[(TeamPartState, &[&str])] =
            &[(Waiting, &["src/a"]), (Waiting, &[]), (Waiting, &["web"])];
        assert_eq!(pick(later, 4), [0, 2]);
        let busy: &[(TeamPartState, &[&str])] = &[(Building, &["src/a"]), (Waiting, &[])];
        assert_eq!(pick(busy, 4), Vec::<usize>::new());
        let loose: &[(TeamPartState, &[&str])] = &[(Building, &[]), (Waiting, &["web"])];
        assert_eq!(pick(loose, 4), Vec::<usize>::new());
        let idle: &[(TeamPartState, &[&str])] = &[(Merged, &["src"]), (Waiting, &[])];
        assert_eq!(pick(idle, 4), [1]);
    }
}
