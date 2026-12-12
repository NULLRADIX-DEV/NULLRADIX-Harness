//! The journal of a project: one entry a day that sessions and runs only add lines to.

use nullradix_domain::{
    MemoryDraft, MemoryEntry, MemoryError, MemoryKind, MemoryScope, MemoryState, Timestamp,
    Validity, local_day_of, memory_body,
};

use super::{
    MEMORY_WRITE_WINDOW_MILLIS, MemoryActor, MemoryChanges, MemoryService, MemoryView,
    check_totals, invalid, memory_invalid,
};
use crate::dispatch::local_time::{day_text, minute_with_offset};
use crate::memory_secrets::refuse_secrets;
use crate::{AppError, FieldProblem};

/// Characters one appended line may hold.
pub const JOURNAL_TEXT_MAX: usize = 1000;
/// Bytes the entry of one day holds at most; a day that is full takes no more lines.
pub const JOURNAL_DAY_MAX: usize = 64 * 1024;

/// What an append did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalAppend {
    pub view: MemoryView,
    /// The line was the first of its day, so the append made the entry.
    pub created: bool,
}

fn text_problem(message: String) -> AppError {
    AppError::invalid("memory-journal-text-invalid", message.clone()).with_fields(vec![
        FieldProblem {
            field: String::from("text"),
            message,
        },
    ])
}

/// One line: the clock time, who wrote it and the text on one line.
fn journal_line(minute: u32, writer: &str, text: &str) -> Result<String, AppError> {
    let text = match memory_body(text) {
        Ok(text) => text,
        Err(MemoryError::BodyEmpty) => return Err(text_problem(String::from("text is empty"))),
        Err(_) => {
            return Err(text_problem(String::from("text holds a control character")));
        }
    };
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() > JOURNAL_TEXT_MAX {
        return Err(text_problem(format!(
            "text is over {JOURNAL_TEXT_MAX} characters; keep a journal line short"
        )));
    }
    Ok(format!(
        "- {:02}:{:02} {writer}: {flat}",
        minute / 60,
        minute % 60
    ))
}

impl MemoryService {
    /// Adds a line to the journal of `project` for today; no version is kept per line.
    pub async fn append_journal(
        &self,
        actor: &MemoryActor,
        project: &str,
        text: &str,
    ) -> Result<JournalAppend, AppError> {
        let writer = match actor {
            MemoryActor::Person => String::from("person"),
            MemoryActor::Agent { writer } => writer
                .clone()
                .ok_or_else(|| memory_invalid(&MemoryError::WriterUnknown))?,
        };
        let project = self.project(project).await?;
        let now = self.clock.now();
        let offset = self.local.offset_minutes(now).await;
        let day = day_text(local_day_of(now, offset));
        let line = journal_line(minute_with_offset(now, offset), &writer, text)?;
        refuse_secrets(vec![("text", line.clone())]).await?;
        let mut write = self.repository.begin(&actor.revision()).await?;
        let (change, created, id) = match write.journal_day(project, &day).await? {
            None => {
                if let MemoryActor::Agent { .. } = actor {
                    let since = Timestamp::from_millis(
                        now.as_millis().saturating_sub(MEMORY_WRITE_WINDOW_MILLIS),
                    );
                    check_totals(write.written_by(&writer, since).await?, &line)?;
                }
                let draft = invalid(MemoryDraft::new(
                    MemoryScope::Project(project),
                    MemoryKind::Journal,
                    &day,
                    &line,
                    &[] as &[String],
                    false,
                    Validity::default(),
                ))?;
                let id = self.ids.next();
                let entry = match actor {
                    MemoryActor::Person => MemoryEntry::by_person(id, draft, now),
                    MemoryActor::Agent { .. } => MemoryEntry::by_agent(id, draft, writer, now),
                };
                (write.insert(&entry).await?, true, id)
            }
            Some(entry) => {
                let record = entry.record();
                if record.state != MemoryState::Active {
                    return Err(AppError::conflict(
                        "memory-state-conflict",
                        format!(
                            "the journal of {day} is {}; restore it first",
                            record.state.as_str()
                        ),
                    ));
                }
                let body = format!("{}\n{line}", record.body);
                if body.len() > JOURNAL_DAY_MAX {
                    return Err(AppError::conflict(
                        "memory-journal-full",
                        format!(
                            "the journal of {day} is full ({JOURNAL_DAY_MAX} bytes); it takes no \
                             more lines today"
                        ),
                    ));
                }
                let id = record.id;
                let version = record.version;
                let changes = MemoryChanges {
                    body: Some(body),
                    ..MemoryChanges::default()
                };
                let updated = invalid(entry.edited(changes, now))?;
                (write.append(&updated, version).await?, false, id)
            }
        };
        write.commit().await?;
        self.signal.notify(&change);
        Ok(JournalAppend {
            view: self.stored(id).await?,
            created,
        })
    }
}
