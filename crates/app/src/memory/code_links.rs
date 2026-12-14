//! Links from a memory entry to a file or a symbol of the code map of a repository.

use nullradix_domain::{
    CodeLink, CodeLinkId, CodeLinkTarget, Id, MemoryEntry, MemoryLinkKind, NewCodeLink, Project,
    Repository, Version,
};
use uuid::Uuid;

use super::{MemoryActor, MemoryService, MemoryView, field, invalid, missing, parse_id};
use crate::AppError;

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
        let now = self.clock.now();
        let mut write = self.repository.begin(&actor.revision()).await?;
        let current = write.entry(id).await?.ok_or_else(|| missing(id))?;
        if current.record().version != expected {
            return Err(AppError::version_conflict("memory entry", id));
        }
        let held = write.code_link_count(id).await?;
        let updated = invalid(current.code_linked(held, now))?;
        let project = scope_project(&current)?;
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
