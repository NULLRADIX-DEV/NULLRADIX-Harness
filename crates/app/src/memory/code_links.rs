//! Links from a memory entry to a file or a symbol of the code map of a repository.

use nullradix_domain::{
    CodeLink, CodeLinkId, CodeLinkTarget, Id, LinkCheck, MemoryEntry, MemoryError, MemoryLinkKind,
    NewCodeLink, Project, Repository, Revision, Version, VersionActor, Via,
};
use uuid::Uuid;

use super::{
    MemoryActor, MemoryService, MemoryView, field, invalid, memory_invalid, missing, parse_id,
};
use crate::AppError;

/// Writer of the review dates an index run sets on entries whose code moved.
pub const CODE_MAP_ACTOR: &str = "code-map";

/// A link as an agent asks for it: the repository by name, a symbol makes it a symbol link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentCodeLink {
    /// Name of a repository of the project; may be left out when the project has one.
    pub repository: Option<String>,
    pub path: String,
    pub symbol: Option<String>,
}

/// What the code map of a repository holds for the target of a link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodeTarget {
    /// No board of the project works in the repository.
    NotInProject,
    /// The repository has no such file, or the file no such symbol.
    Missing,
    /// The symbol was read before body hashes existed; the next index run adds the hash.
    NotHashed,
    /// The target exists; this is its file hash, or the body hash of the symbol.
    Found { fingerprint: String },
}

/// A link as a request names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeLinkInput {
    pub repository: String,
    /// `file` or `symbol`.
    pub kind: String,
    pub path: String,
    /// The qualified name of the symbol; only for kind `symbol`.
    pub symbol: Option<String>,
}

/// A stored link and the entry it went to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeLinked {
    pub link: CodeLink,
    pub view: MemoryView,
}

fn repository_id(text: &str) -> Result<Id<Repository>, AppError> {
    text.trim().parse::<Uuid>().map(Id::from_uuid).map_err(|_| {
        field(
            "memory-code-link-repository",
            "repository",
            String::from("is not a repository id"),
        )
    })
}

impl MemoryService {
    /// The code links of an entry, oldest first; agents read them for entries in force.
    pub async fn code_links(
        &self,
        actor: &MemoryActor,
        id: &str,
    ) -> Result<Vec<CodeLink>, AppError> {
        let id = parse_id(id)?;
        let view = self.repository.get(id).await?.ok_or_else(|| missing(id))?;
        let visible = match actor {
            MemoryActor::Person => true,
            MemoryActor::Agent { .. } => view.entry.in_force(self.clock.now()),
        };
        if !visible {
            return Err(missing(id));
        }
        self.repository.code_links(id).await
    }

    /// Links the entry to a file or symbol that is in the code map now.
    pub async fn add_code_link(
        &self,
        actor: &MemoryActor,
        id: &str,
        input: &CodeLinkInput,
        expected: Version,
    ) -> Result<CodeLinked, AppError> {
        actor.require_person("linking a memory entry to code")?;
        let kind = invalid(MemoryLinkKind::parse(&input.kind))?;
        let target = invalid(CodeLinkTarget::new(
            kind,
            &input.path,
            input.symbol.as_deref(),
        ))?;
        let repository = repository_id(&input.repository)?;
        let id = parse_id(id)?;
        self.link(actor, id, Pick::Id(repository), target, Some(expected))
            .await
    }

    /// Links an entry in force to code for an agent that writes; the version is the current one.
    pub async fn agent_link_code(
        &self,
        actor: &MemoryActor,
        id: &str,
        input: &AgentCodeLink,
    ) -> Result<CodeLinked, AppError> {
        if !matches!(actor, MemoryActor::Agent { writer: Some(_) }) {
            return Err(memory_invalid(&MemoryError::WriterUnknown));
        }
        let kind = if input.symbol.is_some() {
            MemoryLinkKind::Symbol
        } else {
            MemoryLinkKind::File
        };
        let target = invalid(CodeLinkTarget::new(
            kind,
            &input.path,
            input.symbol.as_deref(),
        ))?;
        let id = parse_id(id)?;
        let pick = Pick::Name(input.repository.as_deref().map(str::trim));
        self.link(actor, id, pick, target, None).await
    }

    async fn link(
        &self,
        actor: &MemoryActor,
        id: Id<MemoryEntry>,
        pick: Pick<'_>,
        target: CodeLinkTarget,
        expected: Option<Version>,
    ) -> Result<CodeLinked, AppError> {
        let now = self.clock.now();
        let mut write = self.repository.begin(&actor.revision()).await?;
        let current = write.entry(id).await?.ok_or_else(|| missing(id))?;
        let agent = matches!(actor, MemoryActor::Agent { .. });
        if agent && !current.in_force(now) {
            return Err(missing(id));
        }
        let expected = expected.unwrap_or(current.record().version);
        if current.record().version != expected {
            return Err(AppError::version_conflict("memory entry", id));
        }
        let held = write.code_link_count(id).await?;
        let updated = invalid(current.code_linked(held, now))?;
        let project = scope_project(&current)?;
        let repository = match pick {
            Pick::Id(repository) => repository,
            Pick::Name(name) => pick_by_name(&write.project_repositories(project).await?, name)?,
        };
        let fingerprint = match write.code_target(project, repository, &target).await? {
            CodeTarget::Found { fingerprint } => fingerprint,
            CodeTarget::NotInProject => {
                return Err(field(
                    "memory-code-link-repository",
                    "repository",
                    String::from("is not a repository of the project of the entry"),
                ));
            }
            CodeTarget::Missing => return Err(target_missing(&target)),
            CodeTarget::NotHashed => {
                return Err(AppError::conflict(
                    "memory-code-link-not-ready",
                    "the code map reads this symbol again soon; link it after the next index run",
                ));
            }
        };
        let new = NewCodeLink {
            repository,
            target,
            fingerprint,
            created_at: now,
        };
        let Some(link) = write.add_code_link(id, &new).await? else {
            return Err(AppError::conflict(
                "memory-code-link-exists",
                "the entry is linked to this target already",
            ));
        };
        let change = write.update(&updated, expected).await?;
        write.commit().await?;
        self.signal.notify(&change);
        Ok(CodeLinked {
            link,
            view: self.stored(id).await?,
        })
    }

    /// Drops one code link of the entry.
    pub async fn remove_code_link(
        &self,
        actor: &MemoryActor,
        id: &str,
        link: i64,
        expected: Version,
    ) -> Result<MemoryView, AppError> {
        actor.require_person("removing a code link of a memory entry")?;
        let id = parse_id(id)?;
        let now = self.clock.now();
        let mut write = self.repository.begin(&actor.revision()).await?;
        let current = write.entry(id).await?.ok_or_else(|| missing(id))?;
        if current.record().version != expected {
            return Err(AppError::version_conflict("memory entry", id));
        }
        let updated = invalid(current.code_unlinked(now))?;
        if !write.remove_code_link(id, CodeLinkId::new(link)).await? {
            return Err(AppError::not_found(
                "memory-code-link-not-found",
                format!("the entry has no code link {link}"),
            ));
        }
        let change = write.update(&updated, expected).await?;
        write.commit().await?;
        self.signal.notify(&change);
        self.stored(id).await
    }
}

/// How a request names the repository of a link.
enum Pick<'a> {
    Id(Id<Repository>),
    /// By name; none when the project has only one.
    Name(Option<&'a str>),
}

fn pick_by_name(
    repositories: &[(Id<Repository>, String)],
    name: Option<&str>,
) -> Result<Id<Repository>, AppError> {
    let names = || {
        let mut names: Vec<&str> = repositories.iter().map(|(_, name)| name.as_str()).collect();
        names.sort_unstable();
        names.join(", ")
    };
    let found: Vec<Id<Repository>> = repositories
        .iter()
        .filter(|(_, known)| name.is_none_or(|name| known.eq_ignore_ascii_case(name)))
        .map(|(id, _)| *id)
        .collect();
    match (found.as_slice(), name) {
        ([one], _) => Ok(*one),
        ([], _) if repositories.is_empty() => Err(field(
            "memory-code-link-repository",
            "repository",
            String::from("the project of the entry has no repository"),
        )),
        ([], _) => Err(field(
            "memory-code-link-repository",
            "repository",
            format!("is not a repository of the project; it has {}", names()),
        )),
        (_, _) => Err(field(
            "memory-code-link-repository",
            "repository",
            format!("name one of {}", names()),
        )),
    }
}

impl MemoryService {
    /// Checks the code links into the repository after an index run; how many entries became due.
    pub async fn check_code_links(&self, repository: Id<Repository>) -> Result<u64, AppError> {
        let mut marked = 0;
        for entry in self.repository.code_linked_entries(repository).await? {
            marked += u64::from(self.check_entry(entry, repository).await?);
        }
        Ok(marked)
    }

    /// Settles the links of one entry into the repository; whether the entry became due.
    async fn check_entry(
        &self,
        id: Id<MemoryEntry>,
        repository: Id<Repository>,
    ) -> Result<bool, AppError> {
        let now = self.clock.now();
        let revision =
            Revision::new(VersionActor::Agent(CODE_MAP_ACTOR.to_owned()), Via::Direct).at(now);
        let mut write = self.repository.begin(&revision).await?;
        let Some(current) = write.entry(id).await? else {
            return Ok(false);
        };
        let (mut settled, mut moved) = (false, false);
        for (link, target) in write.code_link_checks(id, repository).await? {
            let check = match target {
                CodeTarget::Found { fingerprint } => link.check(Some(&fingerprint)),
                CodeTarget::Missing => link.check(None),
                // a symbol not hashed yet is checked by the run that hashes it
                CodeTarget::NotHashed | CodeTarget::NotInProject => continue,
            };
            if check == LinkCheck::Same {
                continue;
            }
            moved |= check.marks();
            write.settle_code_link(link.id, &check, now).await?;
            settled = true;
        }
        if !settled {
            return Ok(false);
        }
        let due = if moved { current.code_moved(now) } else { None };
        let change = match &due {
            Some(updated) => Some(write.update(updated, current.record().version).await?),
            None => None,
        };
        write.commit().await?;
        if let Some(change) = &change {
            self.signal.notify(change);
        }
        Ok(change.is_some())
    }
}

/// The project an entry that takes code links belongs to.
fn scope_project(entry: &MemoryEntry) -> Result<Id<Project>, AppError> {
    entry.record().scope.project().ok_or_else(|| {
        field(
            "memory-code-link-scope",
            "scope",
            String::from("the entry has no project"),
        )
    })
}

fn target_missing(target: &CodeLinkTarget) -> AppError {
    match target.symbol() {
        Some(_) => field(
            "memory-code-link-target-missing",
            "symbol",
            String::from("is not in the code map of the repository; check path and qualified name"),
        ),
        None => field(
            "memory-code-link-target-missing",
            "path",
            String::from("is not in the code map of the repository"),
        ),
    }
}

#[async_trait::async_trait]
impl crate::code_map::IndexListener for MemoryService {
    async fn indexed(&self, repository: Id<Repository>) {
        match self.check_code_links(repository).await {
            Ok(0) => {}
            Ok(marked) => {
                tracing::info!(%repository, marked, "memory entries due after code moved");
            }
            Err(error) => tracing::warn!(%repository, %error, "cannot check memory code links"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repos(names: &[&str]) -> Vec<(Id<Repository>, String)> {
        names
            .iter()
            .zip(1_u128..)
            .map(|(name, n)| (Id::from_uuid(Uuid::from_u128(n)), (*name).to_owned()))
            .collect()
    }

    #[test]
    fn a_repository_is_picked_by_name_or_as_the_only_one() {
        let one = repos(&["arches"]);
        assert_eq!(pick_by_name(&one, None).unwrap(), one[0].0);
        assert_eq!(pick_by_name(&one, Some("Arches")).unwrap(), one[0].0);
        let two = repos(&["arches", "bridges"]);
        assert_eq!(pick_by_name(&two, Some("bridges")).unwrap(), two[1].0);
        let unnamed = pick_by_name(&two, None).unwrap_err();
        assert_eq!(unnamed.code(), "memory-code-link-repository");
        assert!(unnamed.fields()[0].message.contains("arches, bridges"));
        let unknown = pick_by_name(&two, Some("canals")).unwrap_err();
        assert!(unknown.fields()[0].message.contains("arches, bridges"));
        let none = pick_by_name(&[], None).unwrap_err();
        assert!(none.fields()[0].message.contains("no repository"));
    }
}
