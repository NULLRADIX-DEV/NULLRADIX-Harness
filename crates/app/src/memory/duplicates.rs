//! Near-duplicate entries by trigram similarity, and merging or lifting them to General.

use std::collections::{HashMap, HashSet};
use std::hash::BuildHasher;

use nullradix_domain::{
    Id, MemoryDetails, MemoryDraft, MemoryEntry, MemoryError, MemoryKind, MemoryScope, MemoryState,
    Revision, Version,
};
use uuid::Uuid;

use super::{MemoryActor, MemoryService, invalid, memory_invalid, missing};
use crate::memory_secrets::{draft_fields, refuse_secrets};
use crate::{AppError, Change, FieldProblem};

/// Trigram Jaccard similarity, in thousandths, from which two entries count as near-duplicates.
pub const DUPLICATE_THRESHOLD: u64 = 600;
/// Characters of a body that are compared and shown; the rest is ignored.
pub const DUPLICATE_TEXT_MAX: usize = 4000;
/// Active entries one scan reads, newest first; older ones are left out.
pub const DUPLICATE_ENTRIES_MAX: usize = 5000;
/// Entries with fewer different trigrams are too short to compare.
pub const DUPLICATE_MIN_TRIGRAMS: usize = 12;
/// Clusters a report holds, most alike first.
pub const DUPLICATE_CLUSTERS_MAX: usize = 100;
/// Entries a cluster shows, and an action or dismissal may name.
pub const DUPLICATE_MEMBERS_MAX: usize = 20;
/// Pairs one scan compares at most; a scan that needs more stops and says so.
const COMPARISONS_MAX: u64 = 4_000_000;

/// An active entry as the scan reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DuplicateCandidate {
    pub id: Id<MemoryEntry>,
    pub scope: MemoryScope,
    pub project_key: Option<String>,
    pub kind: MemoryKind,
    pub title: String,
    /// The first [`DUPLICATE_TEXT_MAX`] characters of the body.
    pub text: String,
    /// The entry follows a file of a source; the file is never changed.
    pub from_file: bool,
    pub version: Version,
}

/// The entries a scan reads.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DuplicateCandidates {
    /// Newest change first, at most the limit asked for.
    pub items: Vec<DuplicateCandidate>,
    /// More active entries exist than were read.
    pub more: bool,
}

/// Entries that are alike, in no order of merit but a stable one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DuplicateCluster {
    /// The lowest similarity among the pairs that tie the cluster together, in thousandths.
    pub similarity: u64,
    /// General first, then by project key; at most [`DUPLICATE_MEMBERS_MAX`].
    pub members: Vec<DuplicateCandidate>,
    /// Entries left out because the cluster is larger than it shows.
    pub more: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DuplicateReport {
    pub clusters: Vec<DuplicateCluster>,
    /// A cap cut the scan: entries, comparisons or clusters were left out.
    pub truncated: bool,
    /// Entries compared.
    pub scanned: u64,
    /// The similarity the scan used, in thousandths.
    pub threshold: u64,
}

/// An entry an action names, with the version the person saw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DuplicateRef {
    pub id: Id<MemoryEntry>,
    pub version: Version,
}

/// What a merge or lift did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DuplicateOutcome {
    /// The entry that stays: the keeper, or the General entry.
    pub entry: Id<MemoryEntry>,
    /// Entries archived and linked to it.
    pub archived: u64,
}

/// Lowercase letters and digits with single spaces between the other runs of characters.
fn normalized(title: &str, text: &str) -> Vec<char> {
    let mut out: Vec<char> = Vec::with_capacity(title.len() + text.len() + 1);
    let mut gap = false;
    for c in title
        .chars()
        .chain(std::iter::once(' '))
        .chain(text.chars())
    {
        if c.is_alphanumeric() {
            if gap && !out.is_empty() {
                out.push(' ');
            }
            gap = false;
            out.extend(c.to_lowercase());
        } else {
            gap = true;
        }
    }
    out
}

/// The different character trigrams of the normalized text, sorted; each is its three chars packed.
fn trigrams(title: &str, text: &str) -> Vec<u64> {
    let chars = normalized(title, text);
    let mut set: Vec<u64> = chars
        .windows(3)
        .map(|w| (u64::from(w[0]) << 42) | (u64::from(w[1]) << 21) | u64::from(w[2]))
        .collect();
    set.sort_unstable();
    set.dedup();
    set
}

/// The trigrams two sorted sets share and all trigrams of either.
fn overlap(a: &[u64], b: &[u64]) -> (u64, u64) {
    let (mut i, mut j, mut shared) = (0, 0, 0u64);
    while i < a.len() && j < b.len() {
        match a[i].cmp(&b[j]) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => {
                shared += 1;
                i += 1;
                j += 1;
            }
        }
    }
    (shared, a.len() as u64 + b.len() as u64 - shared)
}

/// Jaccard similarity of two sorted sets in thousandths, rounded down.
fn jaccard(a: &[u64], b: &[u64]) -> u64 {
    let (shared, all) = overlap(a, b);
    (shared * 1000).checked_div(all).unwrap_or(0)
}

/// The similarity of two entries by title and text in thousandths; 0 when one is too short.
#[must_use]
pub fn similarity(a: (&str, &str), b: (&str, &str)) -> u64 {
    let (a, b) = (trigrams(a.0, a.1), trigrams(b.0, b.1));
    if a.len() < DUPLICATE_MIN_TRIGRAMS || b.len() < DUPLICATE_MIN_TRIGRAMS {
        return 0;
    }
    jaccard(&a, &b)
}

struct Union(Vec<usize>);

impl Union {
    fn find(&mut self, mut x: usize) -> usize {
        while self.0[x] != x {
            self.0[x] = self.0[self.0[x]];
            x = self.0[x];
        }
        x
    }

    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        if a != b {
            self.0[b.max(a)] = a.min(b);
        }
    }
}

fn pair_key(a: Id<MemoryEntry>, b: Id<MemoryEntry>) -> (Uuid, Uuid) {
    let (a, b) = (a.as_uuid(), b.as_uuid());
    (a.min(b), a.max(b))
}

/// The pairs at or above `threshold`, and whether the comparison cap cut the search short.
fn similar_pairs(sets: &[Vec<u64>], threshold: u64) -> (Vec<(usize, usize, u64)>, bool) {
    // prefix filter: a pair shares one of the rarest `n - ceil(t * n) + 1` trigrams of each set
    let mut frequency: HashMap<u64, u32> = HashMap::new();
    for set in sets {
        for token in set {
            *frequency.entry(*token).or_insert(0) += 1;
        }
    }
    let mut order: Vec<usize> = (0..sets.len()).filter(|i| !sets[*i].is_empty()).collect();
    order.sort_by_key(|i| (sets[*i].len(), *i));
    let mut index: HashMap<u64, Vec<usize>> = HashMap::new();
    let mut seen = vec![usize::MAX; sets.len()];
    let mut pairs = Vec::new();
    let mut compared = 0u64;
    for &x in &order {
        let set = &sets[x];
        let size = set.len() as u64;
        let need = (threshold * size).div_ceil(1000).clamp(1, size);
        let prefix = usize::try_from(size - need + 1).unwrap_or(set.len());
        let mut rare: Vec<u64> = set.clone();
        rare.sort_unstable_by_key(|token| (frequency[token], *token));
        rare.truncate(prefix);
        for token in &rare {
            let Some(others) = index.get(token) else {
                continue;
            };
            for &y in others {
                if seen[y] == x {
                    continue;
                }
                seen[y] = x;
                // a smaller set cannot reach the threshold
                if (sets[y].len() as u64) * 1000 < threshold * size {
                    continue;
                }
                compared += 1;
                if compared > COMPARISONS_MAX {
                    return (pairs, true);
                }
                let (shared, all) = overlap(&sets[y], set);
                if shared * 1000 >= threshold * all {
                    pairs.push((y, x, shared * 1000 / all));
                }
            }
        }
        for token in rare {
            index.entry(token).or_default().push(x);
        }
    }
    (pairs, false)
}

/// Groups near-duplicates of `candidates` into clusters; pairs in `dismissed` are not duplicates.
#[must_use]
pub fn find_clusters<S: BuildHasher>(
    candidates: &[DuplicateCandidate],
    dismissed: &HashSet<(Uuid, Uuid), S>,
    threshold: u64,
) -> DuplicateReport {
    let sets: Vec<Vec<u64>> = candidates
        .iter()
        .map(|c| {
            let set = trigrams(&c.title, &c.text);
            if set.len() < DUPLICATE_MIN_TRIGRAMS {
                Vec::new()
            } else {
                set
            }
        })
        .collect();
    let scanned = sets.iter().filter(|set| !set.is_empty()).count() as u64;
    let (pairs, mut truncated) = similar_pairs(&sets, threshold);
    let mut union = Union((0..candidates.len()).collect());
    let mut edges = Vec::new();
    for (a, b, similarity) in pairs {
        if dismissed.contains(&pair_key(candidates[a].id, candidates[b].id)) {
            continue;
        }
        union.join(a, b);
        edges.push((a, similarity));
    }
    let mut weakest: HashMap<usize, u64> = HashMap::new();
    for (a, similarity) in edges {
        let root = union.find(a);
        let slot = weakest.entry(root).or_insert(1000);
        *slot = (*slot).min(similarity);
    }
    let mut groups: HashMap<usize, Vec<usize>> = HashMap::new();
    for i in 0..candidates.len() {
        let root = union.find(i);
        if weakest.contains_key(&root) {
            groups.entry(root).or_default().push(i);
        }
    }
    let mut clusters: Vec<DuplicateCluster> = groups
        .into_iter()
        .map(|(root, mut members)| {
            members.sort_by_key(|i| {
                let c = &candidates[*i];
                (
                    c.scope != MemoryScope::Global,
                    c.project_key.clone(),
                    c.id.as_uuid(),
                )
            });
            let more = members.len().saturating_sub(DUPLICATE_MEMBERS_MAX) as u64;
            members.truncate(DUPLICATE_MEMBERS_MAX);
            DuplicateCluster {
                similarity: weakest[&root],
                members: members.into_iter().map(|i| candidates[i].clone()).collect(),
                more,
            }
        })
        .collect();
    clusters.sort_by(|a, b| {
        b.similarity
            .cmp(&a.similarity)
            .then(b.members.len().cmp(&a.members.len()))
            .then(a.members[0].id.as_uuid().cmp(&b.members[0].id.as_uuid()))
    });
    if clusters.len() > DUPLICATE_CLUSTERS_MAX {
        clusters.truncate(DUPLICATE_CLUSTERS_MAX);
        truncated = true;
    }
    DuplicateReport {
        clusters,
        truncated,
        scanned,
        threshold,
    }
}

fn group_invalid(message: &str) -> AppError {
    AppError::invalid("memory-duplicates-invalid", message.to_owned()).with_fields(vec![
        FieldProblem {
            field: String::from("others"),
            message: message.to_owned(),
        },
    ])
}

/// The entries of an action: no repeats and no more than a cluster shows.
fn check_group(first: DuplicateRef, others: &[DuplicateRef]) -> Result<(), AppError> {
    if others.len() >= DUPLICATE_MEMBERS_MAX {
        return Err(group_invalid("too many entries for one action"));
    }
    let mut ids = HashSet::from([first.id]);
    if others.iter().any(|other| !ids.insert(other.id)) {
        return Err(group_invalid("an entry is named twice"));
    }
    Ok(())
}

/// The stored entry of a reference, active and at the version the person saw.
async fn current(
    write: &mut dyn super::MemoryWrite,
    reference: DuplicateRef,
) -> Result<MemoryEntry, AppError> {
    let entry = write
        .entry(reference.id)
        .await?
        .ok_or_else(|| missing(reference.id))?;
    if entry.record().version != reference.version {
        return Err(AppError::version_conflict("memory entry", reference.id));
    }
    if entry.record().kind == MemoryKind::Journal {
        return Err(group_invalid("a journal entry is not merged"));
    }
    if entry.record().state != MemoryState::Active {
        return Err(memory_invalid(&MemoryError::NotActive(
            entry.record().state.as_str(),
        )));
    }
    Ok(entry)
}

impl MemoryService {
    /// The near-duplicates among the active entries; only the person reads them.
    pub async fn duplicates(&self, actor: &MemoryActor) -> Result<DuplicateReport, AppError> {
        actor.require_person("reading the duplicate memory entries")?;
        let read = self
            .repository
            .duplicate_candidates(DUPLICATE_ENTRIES_MAX, DUPLICATE_TEXT_MAX)
            .await?;
        let dismissed: HashSet<(Uuid, Uuid)> = self
            .repository
            .duplicate_dismissals()
            .await?
            .into_iter()
            .map(|(a, b)| pair_key(a, b))
            .collect();
        let more = read.more;
        let mut report = tokio::task::spawn_blocking(move || {
            find_clusters(&read.items, &dismissed, DUPLICATE_THRESHOLD)
        })
        .await
        .map_err(|error| AppError::internal(std::io::Error::other(error.to_string())))?;
        report.truncated |= more;
        Ok(report)
    }

    /// Archives `others` and links them to `keeper`, which stays as it is.
    pub async fn merge_duplicates(
        &self,
        actor: &MemoryActor,
        keeper: DuplicateRef,
        others: &[DuplicateRef],
    ) -> Result<DuplicateOutcome, AppError> {
        actor.require_person("merging duplicate memory entries")?;
        if others.is_empty() {
            return Err(group_invalid("name at least one entry to merge"));
        }
        check_group(keeper, others)?;
        let now = self.clock.now();
        let mut write = self.repository.begin(&Revision::person()).await?;
        current(write.as_mut(), keeper).await?;
        let mut changes: Vec<Change> = Vec::new();
        for other in others {
            let entry = current(write.as_mut(), *other).await?;
            let archived = invalid(entry.archived(now))?;
            changes.push(write.update(&archived, other.version).await?);
            write.supersede(keeper.id, other.id, now).await?;
        }
        write.commit().await?;
        for change in &changes {
            self.signal.notify(change);
        }
        Ok(DuplicateOutcome {
            entry: keeper.id,
            archived: others.len() as u64,
        })
    }

    /// Lifts `source` to General (or reuses it there) and archives the copies, each linked to it.
    pub async fn lift_duplicates(
        &self,
        actor: &MemoryActor,
        source: DuplicateRef,
        others: &[DuplicateRef],
    ) -> Result<DuplicateOutcome, AppError> {
        actor.require_person("lifting memory entries to General")?;
        check_group(source, others)?;
        let now = self.clock.now();
        let mut write = self.repository.begin(&Revision::person()).await?;
        let first = current(write.as_mut(), source).await?;
        let mut changes: Vec<Change> = Vec::new();
        let (target, replaced) = if first.record().scope == MemoryScope::Global {
            (source.id, others.to_vec())
        } else {
            let record = first.record();
            let draft = MemoryDraft {
                scope: MemoryScope::Global,
                kind: record.kind,
                title: record.title.clone(),
                body: record.body.clone(),
                tags: record.tags.clone(),
                always: record.always,
                validity: record.validity,
                details: MemoryDetails {
                    origin_ref: None,
                    ..record.details.clone()
                },
            };
            refuse_secrets(draft_fields(&draft)).await?;
            let id = self.ids.next();
            changes.push(
                write
                    .insert(&MemoryEntry::by_person(id, draft, now))
                    .await?,
            );
            let mut all = vec![source];
            all.extend_from_slice(others);
            (id, all)
        };
        if replaced.is_empty() {
            return Err(group_invalid("name at least one project entry to lift"));
        }
        for copy in &replaced {
            let entry = current(write.as_mut(), *copy).await?;
            let archived = invalid(entry.archived(now))?;
            changes.push(write.update(&archived, copy.version).await?);
            write.supersede(target, copy.id, now).await?;
        }
        write.commit().await?;
        for change in &changes {
            self.signal.notify(change);
        }
        Ok(DuplicateOutcome {
            entry: target,
            archived: replaced.len() as u64,
        })
    }

    /// Remembers that these entries are not duplicates of each other.
    pub async fn dismiss_duplicates(
        &self,
        actor: &MemoryActor,
        ids: &[Id<MemoryEntry>],
    ) -> Result<(), AppError> {
        actor.require_person("dismissing duplicate memory entries")?;
        let unique: HashSet<Id<MemoryEntry>> = ids.iter().copied().collect();
        if unique.len() != ids.len() || ids.len() < 2 || ids.len() > DUPLICATE_MEMBERS_MAX {
            return Err(group_invalid("name 2 to 20 different entries"));
        }
        for id in ids {
            self.stored(*id).await?;
        }
        let mut pairs = Vec::new();
        for (i, a) in ids.iter().enumerate() {
            for b in &ids[i + 1..] {
                let (low, high) = pair_key(*a, *b);
                pairs.push((Id::from_uuid(low), Id::from_uuid(high)));
            }
        }
        self.repository
            .dismiss_duplicates(&pairs, self.clock.now())
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(n: u128, title: &str, text: &str, scope: MemoryScope) -> DuplicateCandidate {
        DuplicateCandidate {
            id: Id::from_uuid(Uuid::from_u128(n)),
            scope,
            project_key: None,
            kind: MemoryKind::Knowledge,
            title: title.to_owned(),
            text: text.to_owned(),
            from_file: false,
            version: Version::INITIAL,
        }
    }

    const LESSON: &str = "Heredocs unescape backslashes in the Bash tool, so write files that \
         contain backslashes with the Write or Edit tools instead of a shell heredoc.";

    #[test]
    fn normalizing_ignores_case_punctuation_and_spacing() {
        let upper = LESSON.to_uppercase();
        let a = similarity(("Heredoc Escapes", LESSON), ("heredoc  escapes", &upper));
        assert_eq!(a, 1000);
        let b = similarity(("Heredoc escapes", LESSON), ("Heredoc escapes!!", LESSON));
        assert_eq!(b, 1000);
    }

    #[test]
    fn unrelated_and_too_short_texts_score_low_or_nothing() {
        let other = "The release pipeline signs the installer and uploads it to the update feed.";
        assert!(similarity(("Heredoc", LESSON), ("Release", other)) < 200);
        assert_eq!(similarity(("Hi", "ok"), ("Hi", "ok")), 0);
    }

    #[test]
    fn a_small_edit_stays_above_the_threshold_and_a_rewrite_falls_below() {
        let edited = LESSON.replace("instead of a shell heredoc", "rather than a heredoc");
        let near = similarity(("Heredoc", LESSON), ("Heredoc", &edited));
        assert!(near >= DUPLICATE_THRESHOLD, "{near}");
        let rewritten = "Use the Write tool for files with backslashes; shells eat them.";
        let far = similarity(("Heredoc", LESSON), ("Heredoc", rewritten));
        assert!(far < DUPLICATE_THRESHOLD, "{far}");
    }

    #[test]
    fn clusters_join_transitively_and_skip_dismissed_pairs() {
        let at =
            |i: usize| LESSON.replace("shell heredoc", &format!("shell heredoc{}", "x".repeat(i)));
        let project = MemoryScope::Project(Id::from_uuid(Uuid::from_u128(99)));
        let items = vec![
            candidate(1, "Heredoc", &at(0), project),
            candidate(2, "Heredoc", &at(1), MemoryScope::Global),
            candidate(3, "Heredoc", &at(2), project),
            candidate(
                4,
                "Unrelated",
                "Nothing like the others lives in this entry at all.",
                project,
            ),
        ];
        let report = find_clusters(&items, &HashSet::new(), DUPLICATE_THRESHOLD);
        assert_eq!(report.clusters.len(), 1);
        let ids: Vec<u128> = report.clusters[0]
            .members
            .iter()
            .map(|m| m.id.as_uuid().as_u128())
            .collect();
        // General first
        assert_eq!(ids, [2, 1, 3]);
        assert_eq!(report.scanned, 4);
        let dismissed = HashSet::from([
            pair_key(items[0].id, items[1].id),
            pair_key(items[1].id, items[2].id),
            pair_key(items[0].id, items[2].id),
        ]);
        let none = find_clusters(&items, &dismissed, DUPLICATE_THRESHOLD);
        assert_eq!(none.clusters, []);
        let one = HashSet::from([pair_key(items[0].id, items[1].id)]);
        // the other two pairs still tie all three together
        assert_eq!(
            find_clusters(&items, &one, DUPLICATE_THRESHOLD).clusters[0]
                .members
                .len(),
            3
        );
    }

    #[test]
    fn the_prefix_filter_finds_what_a_full_comparison_finds() {
        let mut items = Vec::new();
        let mut state = 7u64;
        let mut word = || {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            format!("w{}", (state >> 33) % 40)
        };
        for n in 0..60u128 {
            let text: Vec<String> = (0..30).map(|_| word()).collect();
            items.push(candidate(
                n + 1,
                "note",
                &text.join(" "),
                MemoryScope::Global,
            ));
        }
        let sets: Vec<Vec<u64>> = items.iter().map(|c| trigrams(&c.title, &c.text)).collect();
        for threshold in [500, 600, 800] {
            let (found, truncated) = similar_pairs(&sets, threshold);
            assert!(!truncated);
            let mut found: Vec<(usize, usize)> = found
                .into_iter()
                .map(|(a, b, _)| (a.min(b), a.max(b)))
                .collect();
            found.sort_unstable();
            let mut all = Vec::new();
            for a in 0..sets.len() {
                for b in a + 1..sets.len() {
                    let (shared, union) = overlap(&sets[a], &sets[b]);
                    if shared * 1000 >= threshold * union {
                        all.push((a, b));
                    }
                }
            }
            assert_eq!(found, all, "threshold {threshold}");
        }
    }

    #[test]
    fn a_pair_exactly_at_the_threshold_counts_and_one_below_does_not() {
        // three of five different trigrams are shared: 0.6
        let sets = vec![vec![1, 2, 3, 4], vec![1, 2, 3, 5]];
        let (at, _) = similar_pairs(&sets, 600);
        assert_eq!(at, [(0, 1, 600)]);
        let (above, _) = similar_pairs(&sets, 601);
        assert_eq!(above, []);
    }

    #[test]
    fn the_member_and_cluster_caps_truncate() {
        let items: Vec<DuplicateCandidate> = (0..30)
            .map(|n| candidate(n + 1, "same", LESSON, MemoryScope::Global))
            .collect();
        let report = find_clusters(&items, &HashSet::new(), DUPLICATE_THRESHOLD);
        assert_eq!(report.clusters.len(), 1);
        assert_eq!(report.clusters[0].members.len(), DUPLICATE_MEMBERS_MAX);
        assert_eq!(report.clusters[0].more, 10);
        assert_eq!(report.clusters[0].similarity, 1000);
    }
}
