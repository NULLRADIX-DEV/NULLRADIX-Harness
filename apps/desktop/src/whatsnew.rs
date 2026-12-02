//! The release notes of an update, kept from the install until the new version has shown them.

use std::fs::{self, File};
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

const FILE: &str = "whats-new.json";

/// The longest release note the shell stores or serves.
pub(crate) const NOTES_MAX_BYTES: usize = 64 * 1024;

/// The most bytes read from the file; escapes make the JSON longer than its text.
const FILE_MAX_BYTES: u64 = 1 << 20;

/// What an update announces.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Note {
    pub(crate) version: String,
    pub(crate) notes: String,
}

impl Note {
    pub(crate) fn new(version: &str, notes: Option<&str>) -> Self {
        Self {
            version: version.to_owned(),
            notes: cap_notes(notes.unwrap_or_default()),
        }
    }
}

/// The text without outer blanks, cut at a character boundary below the cap.
pub(crate) fn cap_notes(text: &str) -> String {
    let text = text.trim();
    if text.len() <= NOTES_MAX_BYTES {
        return text.to_owned();
    }
    let end = (0..=NOTES_MAX_BYTES)
        .rev()
        .find(|end| text.is_char_boundary(*end))
        .unwrap_or(0);
    text[..end].to_owned()
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum NoteError {
    #[error("cannot keep the release notes in {}: {source}", path.display())]
    Write { path: PathBuf, source: io::Error },
    #[error("cannot read the release notes in {}: {source}", path.display())]
    Read { path: PathBuf, source: io::Error },
    #[error("cannot remove the release notes in {}: {source}", path.display())]
    Remove { path: PathBuf, source: io::Error },
}

/// What the file held when the app started.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Loaded {
    Nothing,
    /// The app runs the version the file names.
    Announce(Note),
    /// The file named another version, or no version at all; it is gone now.
    Dropped(String),
}

pub(crate) fn keep(dir: &Path, note: &Note) -> Result<(), NoteError> {
    let path = dir.join(FILE);
    let text = serde_json::to_vec(note).map_err(|error| NoteError::Write {
        path: path.clone(),
        source: io::Error::other(error),
    })?;
    fs::create_dir_all(dir)
        .and_then(|()| fs::write(&path, text))
        .map_err(|source| NoteError::Write { path, source })
}

/// Reads the file; the note counts only for the version that runs now.
pub(crate) fn load(dir: &Path, running: &str) -> Result<Loaded, NoteError> {
    let path = dir.join(FILE);
    let file = match File::open(&path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Loaded::Nothing),
        Err(source) => return Err(NoteError::Read { path, source }),
    };
    let mut text = Vec::new();
    file.take(FILE_MAX_BYTES + 1)
        .read_to_end(&mut text)
        .map_err(|source| NoteError::Read {
            path: path.clone(),
            source,
        })?;
    let within = u64::try_from(text.len()).is_ok_and(|len| len <= FILE_MAX_BYTES);
    let note = if within {
        serde_json::from_slice::<Note>(&text).ok()
    } else {
        None
    };
    match note {
        Some(note) if note.version == running => Ok(Loaded::Announce(Note {
            notes: cap_notes(&note.notes),
            ..note
        })),
        other => {
            clear(dir)?;
            let named = other.map_or_else(|| String::from("an unreadable note"), |n| n.version);
            Ok(Loaded::Dropped(named))
        }
    }
}

/// Removes the file; a file that is not there counts as removed.
pub(crate) fn clear(dir: &Path) -> Result<(), NoteError> {
    let path = dir.join(FILE);
    match fs::remove_file(&path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(NoteError::Remove {
            path,
            source: error,
        }),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(version: &str, notes: &str) -> Note {
        Note::new(version, Some(notes))
    }

    #[test]
    fn a_note_for_the_running_version_is_announced_until_cleared() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(load(dir.path(), "0.9.0").unwrap(), Loaded::Nothing);
        keep(dir.path(), &note("0.9.0", "Fixed things")).unwrap();
        let expected = Loaded::Announce(note("0.9.0", "Fixed things"));
        assert_eq!(load(dir.path(), "0.9.0").unwrap(), expected);
        // a second start before the person has seen it announces it again
        assert_eq!(load(dir.path(), "0.9.0").unwrap(), expected);
        clear(dir.path()).unwrap();
        assert_eq!(load(dir.path(), "0.9.0").unwrap(), Loaded::Nothing);
        clear(dir.path()).unwrap();
    }

    #[test]
    fn a_note_for_another_version_is_dropped_with_its_file() {
        let dir = tempfile::tempdir().unwrap();
        for running in ["0.8.0", "1.0.0"] {
            keep(dir.path(), &note("0.9.0", "Fixed things")).unwrap();
            assert_eq!(
                load(dir.path(), running).unwrap(),
                Loaded::Dropped(String::from("0.9.0"))
            );
            assert!(!dir.path().join(FILE).exists());
        }
    }

    #[test]
    fn an_unreadable_file_is_dropped_too() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(FILE), "not json").unwrap();
        assert!(matches!(
            load(dir.path(), "0.9.0").unwrap(),
            Loaded::Dropped(_)
        ));
        assert!(!dir.path().join(FILE).exists());
        let huge = vec![b' '; usize::try_from(FILE_MAX_BYTES).unwrap() + 1];
        fs::write(dir.path().join(FILE), huge).unwrap();
        assert!(matches!(
            load(dir.path(), "0.9.0").unwrap(),
            Loaded::Dropped(_)
        ));
        assert!(!dir.path().join(FILE).exists());
    }

    #[test]
    fn the_notes_are_cut_at_the_cap_on_a_character_boundary() {
        let at_cap = "a".repeat(NOTES_MAX_BYTES);
        assert_eq!(cap_notes(&at_cap), at_cap);
        assert_eq!(cap_notes(&format!("{at_cap}a")), at_cap);
        // a 3-byte character straddling the cap goes whole
        let straddle = format!("{}\u{20ac}", "a".repeat(NOTES_MAX_BYTES - 1));
        assert_eq!(cap_notes(&straddle), "a".repeat(NOTES_MAX_BYTES - 1));
        assert_eq!(cap_notes("  text \n"), "text");
        assert_eq!(Note::new("1", None).notes, "");
    }

    #[test]
    fn a_stored_note_above_the_cap_is_served_capped() {
        let dir = tempfile::tempdir().unwrap();
        let long = Note {
            version: String::from("0.9.0"),
            notes: "b".repeat(NOTES_MAX_BYTES + 1),
        };
        fs::write(dir.path().join(FILE), serde_json::to_vec(&long).unwrap()).unwrap();
        let Loaded::Announce(served) = load(dir.path(), "0.9.0").unwrap() else {
            panic!("the note names the running version");
        };
        assert_eq!(served.notes.len(), NOTES_MAX_BYTES);
    }

    #[test]
    fn keeping_a_long_note_stores_it_capped() {
        let dir = tempfile::tempdir().unwrap();
        keep(dir.path(), &note("0.9.0", &"c".repeat(NOTES_MAX_BYTES + 1))).unwrap();
        let Loaded::Announce(served) = load(dir.path(), "0.9.0").unwrap() else {
            panic!("the note names the running version");
        };
        assert_eq!(served.notes.len(), NOTES_MAX_BYTES);
    }
}
