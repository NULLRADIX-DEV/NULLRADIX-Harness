//! Which files may be read: Claude transcripts in `projects`, Codex rollouts in `sessions`.

use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, PoisonError, RwLock};

use nullradix_app::AppError;
use nullradix_app::session_detail::{check_transcript_path, transcript_path_invalid};
use nullradix_domain::RunnerOs;

use super::codex;

/// Claude Code keeps the transcripts of a config folder in this subfolder.
const PROJECTS: &str = "projects";

/// The reader a transcript belongs to, decided once by the guard from the requested path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Claude,
    Codex,
}

impl Kind {
    fn of(file: &Path) -> Self {
        if codex::is_rollout(file) {
            Self::Codex
        } else {
            Self::Claude
        }
    }

    /// The subfolder of a config folder that holds files of this kind.
    fn folder(self) -> &'static str {
        match self {
            Self::Claude => PROJECTS,
            Self::Codex => codex::SESSIONS,
        }
    }
}

/// Config folders allowed to be read, shared with whoever keeps them current.
#[derive(Debug, Clone, Default)]
pub struct TranscriptRoots(Arc<RwLock<Vec<PathBuf>>>);

impl TranscriptRoots {
    #[must_use]
    pub fn new(roots: Vec<PathBuf>) -> Self {
        Self(Arc::new(RwLock::new(roots)))
    }

    /// Replaces the folders; guards sharing this handle see them at once.
    pub fn replace(&self, roots: Vec<PathBuf>) {
        *self.0.write().unwrap_or_else(PoisonError::into_inner) = roots;
    }

    #[must_use]
    pub fn get(&self) -> Vec<PathBuf> {
        self.0
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl PartialEq for TranscriptRoots {
    fn eq(&self, other: &Self) -> bool {
        self.get() == other.get()
    }
}

impl Eq for TranscriptRoots {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TranscriptGuard {
    roots: TranscriptRoots,
    fold: bool,
}

/// Parts of a path, folded where the file system ignores case.
fn parts(path: &Path, fold: bool) -> Vec<String> {
    path.components()
        .map(|part| {
            let part = part.as_os_str().to_string_lossy();
            if fold {
                part.to_lowercase()
            } else {
                part.into_owned()
            }
        })
        .collect()
}

/// A folder name as Claude Code encodes a cwd: `-home-x` or `C--Users-x`.
fn encoded_cwd(folder: &str) -> bool {
    let bytes = folder.as_bytes();
    let shaped = bytes.first() == Some(&b'-')
        || (bytes.len() > 2 && bytes[0].is_ascii_alphabetic() && &bytes[1..3] == b"--");
    shaped
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'-')
}

#[cfg(windows)]
fn is_link(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const REPARSE_POINT: u32 = 0x400;
    meta.file_attributes() & REPARSE_POINT != 0 || meta.file_type().is_symlink()
}

#[cfg(not(windows))]
fn is_link(meta: &fs::Metadata) -> bool {
    meta.file_type().is_symlink()
}

fn unavailable(error: &io::Error) -> AppError {
    AppError::unavailable("runner-failed", format!("the runner failed: {error}"))
}

impl TranscriptGuard {
    /// Allows `projects` and `sessions` of the config folders `roots`, and any named `projects`.
    #[cfg(test)]
    pub(crate) fn new(roots: Vec<PathBuf>) -> Self {
        Self::shared(TranscriptRoots::new(roots))
    }

    /// Like `new`, with folders changing while the guard lives.
    pub(crate) fn shared(roots: TranscriptRoots) -> Self {
        Self {
            roots,
            fold: RunnerOs::current().ignores_path_case(),
        }
    }

    /// The config folder holding `file`: a listed one; a Claude transcript may also name its own.
    fn root_of(&self, file: &Path, kind: Kind) -> Option<PathBuf> {
        let wanted = parts(file, self.fold);
        let listed = self.roots.get().into_iter().find(|root| {
            let allowed = parts(&root.join(kind.folder()), self.fold);
            wanted.len() > allowed.len() && wanted.starts_with(&allowed)
        });
        // Codex homes are account folders, always listed; the shape of a path proves nothing
        match kind {
            Kind::Codex => listed,
            Kind::Claude => listed.or_else(|| Self::named_root(file)),
        }
    }

    /// Hooks report transcripts of any config folder: `<root>/projects/<encoded cwd>/.../<file>`.
    fn named_root(file: &Path) -> Option<PathBuf> {
        let names: Vec<Component<'_>> = file.components().collect();
        let at = names.iter().enumerate().position(|(index, part)| {
            // Claude Code always writes `projects` in lowercase
            matches!(part, Component::Normal(name) if *name == PROJECTS)
                && names[..index]
                    .iter()
                    .any(|above| matches!(above, Component::Normal(_)))
                && names.len() > index + 2
                && matches!(names[index + 1], Component::Normal(folder) if encoded_cwd(&folder.to_string_lossy()))
        })?;
        Some(names[..at].iter().collect())
    }

    /// The transcript and its kind; `None` when gone or no file; links and strangers fail.
    pub(crate) fn file(&self, path: &str) -> Result<Option<(PathBuf, Kind)>, AppError> {
        check_transcript_path(path)?;
        let file = PathBuf::from(path);
        let kind = Kind::of(&file);
        let Some(root) = self.root_of(&file, kind) else {
            return Err(transcript_path_invalid(path));
        };
        let meta = match fs::symlink_metadata(&file) {
            Ok(meta) => meta,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(unavailable(&error)),
        };
        if is_link(&meta) {
            return Err(transcript_path_invalid(path));
        }
        if !meta.is_file() {
            return Ok(None);
        }
        // a link in a folder above must not lead out of `projects` (or `sessions`) either
        let (Ok(real), Ok(folder)) = (
            fs::canonicalize(&file),
            fs::canonicalize(root.join(kind.folder())),
        ) else {
            return Ok(None);
        };
        if !real.starts_with(&folder) {
            return Err(transcript_path_invalid(path));
        }
        Ok(Some((real, kind)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(path: &Path) -> String {
        path.to_string_lossy().into_owned()
    }

    /// A config folder with a transcript in its `projects` folder.
    fn config() -> (nullradix_testkit::TestDir, PathBuf, PathBuf) {
        let dir = nullradix_testkit::tempdir();
        let root = dir.path().join("claude");
        let folder = root.join("projects").join("-work-demo");
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join("s.jsonl");
        fs::write(&file, "{}\n").unwrap();
        (dir, root, file)
    }

    #[test]
    fn a_transcript_below_projects_of_a_config_folder_passes() {
        let (_dir, root, file) = config();
        let guard = TranscriptGuard::new(vec![root.clone()]);
        let found = guard.file(&text(&file)).unwrap().unwrap();
        assert_eq!(found, (fs::canonicalize(&file).unwrap(), Kind::Claude));
        let gone = file.with_file_name("gone.jsonl");
        assert_eq!(guard.file(&text(&gone)).unwrap(), None);
        let folder = file.with_file_name("folder.jsonl");
        fs::create_dir(&folder).unwrap();
        assert_eq!(guard.file(&text(&folder)).unwrap(), None);
    }

    #[test]
    fn a_config_folder_added_while_the_guard_lives_is_read_at_once() {
        let dir = nullradix_testkit::tempdir();
        let root = dir.path().join("accounts").join("max");
        // not shaped like an encoded working folder; only a listed root allows it
        let folder = root.join("projects").join("plain");
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join("s.jsonl");
        fs::write(&file, "{}\n").unwrap();

        let roots = TranscriptRoots::new(Vec::new());
        let guard = TranscriptGuard::shared(roots.clone());
        assert_eq!(
            guard.file(&text(&file)).unwrap_err().code(),
            "transcript-path-invalid"
        );
        roots.replace(vec![root]);
        assert!(guard.file(&text(&file)).unwrap().is_some());
        roots.replace(Vec::new());
        assert!(guard.file(&text(&file)).is_err());
    }
    #[test]
    fn a_listed_config_folder_counts_and_a_file_beside_projects_does_not() {
        let (_dir, root, file) = config();
        let other = nullradix_testkit::tempdir();
        let guard = TranscriptGuard::new(vec![other.path().to_path_buf(), root.clone()]);
        assert!(guard.file(&text(&file)).unwrap().is_some());
        let loose = root.join("s.jsonl");
        fs::write(&loose, "{}\n").unwrap();
        let none = TranscriptGuard::new(Vec::new());
        for guard in [&guard, &none] {
            assert_eq!(
                guard.file(&text(&loose)).unwrap_err().code(),
                "transcript-path-invalid"
            );
        }
    }

    #[test]
    fn a_transcript_of_another_config_folder_passes_by_its_shape() {
        let (_dir, root, file) = config();
        let guard = TranscriptGuard::new(Vec::new());
        let found = guard.file(&text(&file)).unwrap().unwrap();
        assert_eq!(found, (fs::canonicalize(&file).unwrap(), Kind::Claude));
        let nested = root.join("projects").join("-work-demo").join("deep");
        fs::create_dir_all(&nested).unwrap();
        let sub = nested.join("agent.jsonl");
        fs::write(&sub, "{}\n").unwrap();
        assert!(guard.file(&text(&sub)).unwrap().is_some());
    }

    /// A Codex home with a rollout of its day folder `sessions/2026/12/14`.
    fn codex_home() -> (nullradix_testkit::TestDir, PathBuf, PathBuf) {
        let dir = nullradix_testkit::tempdir();
        let home = dir.path().join("codex");
        let folder = home.join("sessions").join("2026").join("12").join("14");
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join("rollout-2026-12-14T09-00-00-abc.jsonl");
        fs::write(&file, "{}\n").unwrap();
        (dir, home, file)
    }

    #[test]
    fn a_codex_rollout_below_sessions_of_a_listed_home_passes() {
        let (_dir, home, file) = codex_home();
        let found = TranscriptGuard::new(vec![home.clone()])
            .file(&text(&file))
            .unwrap();
        assert_eq!(found, Some((fs::canonicalize(&file).unwrap(), Kind::Codex)));
        // other files of the home and of `sessions` stay closed
        let other = file.with_file_name("notes.jsonl");
        let loose = home.join("sessions").join("rollout-x.jsonl");
        let history = home.join("history.jsonl");
        for path in [&other, &loose, &history] {
            fs::write(path, "{}\n").unwrap();
            let guard = TranscriptGuard::new(vec![home.clone()]);
            let error = guard.file(&text(path)).unwrap_err();
            assert_eq!(error.code(), "transcript-path-invalid", "{path:?}");
        }
    }

    #[test]
    fn a_rollout_of_a_home_that_is_not_listed_is_refused() {
        let (_dir, _home, file) = codex_home();
        let elsewhere = nullradix_testkit::tempdir();
        for roots in [Vec::new(), vec![elsewhere.path().to_path_buf()]] {
            let error = TranscriptGuard::new(roots).file(&text(&file)).unwrap_err();
            assert_eq!(error.code(), "transcript-path-invalid");
        }
    }

    #[test]
    fn a_rollout_that_is_a_link_is_refused() {
        let (_dir, home, file) = codex_home();
        let secret = home.join("secret.jsonl");
        fs::write(&secret, "{}\n").unwrap();
        let link = file.with_file_name("rollout-2026-12-14T10-00-00-link.jsonl");
        if !link_to(&secret, &link) {
            return;
        }
        let error = TranscriptGuard::new(vec![home])
            .file(&text(&link))
            .unwrap_err();
        assert_eq!(error.code(), "transcript-path-invalid");
    }

    #[test]
    fn a_sessions_folder_linking_to_another_name_stays_a_rollout() {
        let dir = nullradix_testkit::tempdir();
        let home = dir.path().join("codex");
        let store = dir.path().join("store").join("2026").join("12").join("14");
        fs::create_dir_all(&store).unwrap();
        fs::write(store.join("rollout-2026-12-14T09-00-00-abc.jsonl"), "{}\n").unwrap();
        fs::create_dir_all(&home).unwrap();
        if !link_to(&dir.path().join("store"), &home.join("sessions")) {
            return;
        }
        let path = home
            .join("sessions")
            .join("2026")
            .join("12")
            .join("14")
            .join("rollout-2026-12-14T09-00-00-abc.jsonl");
        let (_, kind) = TranscriptGuard::new(vec![home])
            .file(&text(&path))
            .unwrap()
            .unwrap();
        assert_eq!(kind, Kind::Codex);
    }

    #[test]
    fn a_sessions_folder_that_is_a_link_out_of_sessions_is_refused() {
        let (_dir, home, _file) = codex_home();
        let secret = home.join("secrets");
        let day = secret.join("12").join("14");
        fs::create_dir_all(&day).unwrap();
        fs::write(day.join("rollout-2026-12-14T09-00-00-abc.jsonl"), "{}\n").unwrap();
        let link = home.join("sessions").join("2025");
        if !link_to(&secret, &link) {
            return;
        }
        let path = link
            .join("12")
            .join("14")
            .join("rollout-2026-12-14T09-00-00-abc.jsonl");
        let error = TranscriptGuard::new(vec![home])
            .file(&text(&path))
            .unwrap_err();
        assert_eq!(error.code(), "transcript-path-invalid");
    }

    #[test]
    fn a_path_without_the_projects_shape_is_refused() {
        let (_dir, root, _file) = config();
        let guard = TranscriptGuard::new(Vec::new());
        let history = root.join("history.jsonl");
        let direct = root.join("projects").join("s.jsonl");
        let other = root.join("other").join("demo");
        fs::create_dir_all(&other).unwrap();
        let strange = other.join("s.jsonl");
        for path in [&history, &direct, &strange] {
            fs::write(path, "{}\n").unwrap();
            let error = guard.file(&text(path)).unwrap_err();
            assert_eq!(error.code(), "transcript-path-invalid", "{path:?}");
        }
        let bare = Path::new("/projects/demo/s.jsonl");
        assert_eq!(
            guard.file(&text(bare)).unwrap_err().code(),
            "transcript-path-invalid"
        );
    }

    #[test]
    fn a_derived_root_needs_lowercase_projects_and_an_encoded_cwd() {
        let (_dir, root, _file) = config();
        let guard = TranscriptGuard::new(Vec::new());
        let plain = root.join("projects").join("app").join("data.jsonl");
        let shouted = root.join("Projects").join("-work-demo").join("s.jsonl");
        for path in [&plain, &shouted] {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "{}\n").unwrap();
            let error = guard.file(&text(path)).unwrap_err();
            assert_eq!(error.code(), "transcript-path-invalid", "{path:?}");
        }
    }

    #[test]
    fn encoded_cwds_look_like_claude_code_writes_them() {
        assert!(encoded_cwd("-home-x-repo"));
        assert!(encoded_cwd(
            "C--Users-ben-repos--NULLRADIX-NullRadix-Harness"
        ));
        for name in ["app", "demo", "-home/x", "C-Users", "-a b", ""] {
            assert!(!encoded_cwd(name), "{name}");
        }
    }

    #[test]
    fn a_unc_path_stays_refused_even_in_the_projects_shape() {
        let guard = TranscriptGuard::new(Vec::new());
        for path in [
            "\\\\host\\share\\.claude\\projects\\demo\\s.jsonl",
            "//host/share/.claude/projects/demo/s.jsonl",
            "\\\\?\\UNC\\host\\share\\.claude\\projects\\demo\\s.jsonl",
        ] {
            assert_eq!(
                guard.file(path).unwrap_err().code(),
                "transcript-path-invalid",
                "{path}"
            );
        }
    }

    #[test]
    fn files_beside_projects_or_in_it_directly_are_refused() {
        let (_dir, root, _file) = config();
        let guard = TranscriptGuard::new(vec![root.clone()]);
        let beside = root.join("history.jsonl");
        fs::write(&beside, "{}\n").unwrap();
        let outside = root.join("projects-extra");
        fs::create_dir_all(&outside).unwrap();
        let near = outside.join("s.jsonl");
        fs::write(&near, "{}\n").unwrap();
        for path in [beside, near, root.join("projects")] {
            let error = guard.file(&text(&path)).unwrap_err();
            assert_eq!(error.code(), "transcript-path-invalid", "{path:?}");
        }
    }

    #[test]
    fn a_file_that_is_a_link_is_refused() {
        let (_dir, root, file) = config();
        let secret = root.join("secret.jsonl");
        fs::write(&secret, "{}\n").unwrap();
        let link = file.with_file_name("link.jsonl");
        if !link_to(&secret, &link) {
            return;
        }
        for roots in [vec![root], Vec::new()] {
            let error = TranscriptGuard::new(roots).file(&text(&link)).unwrap_err();
            assert_eq!(error.code(), "transcript-path-invalid");
        }
    }

    #[test]
    fn a_folder_that_is_a_link_out_of_projects_is_refused() {
        let (_dir, root, _file) = config();
        let secret = root.join("secrets");
        fs::create_dir_all(&secret).unwrap();
        fs::write(secret.join("s.jsonl"), "{}\n").unwrap();
        let link = root.join("projects").join("escape");
        if !link_to(&secret, &link) {
            return;
        }
        for roots in [vec![root], Vec::new()] {
            let guard = TranscriptGuard::new(roots);
            let error = guard.file(&text(&link.join("s.jsonl"))).unwrap_err();
            assert_eq!(error.code(), "transcript-path-invalid");
        }
    }

    /// Makes `link` point at `target`; false when this machine may not create links.
    fn link_to(target: &Path, link: &Path) -> bool {
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(target, link);
        #[cfg(windows)]
        let made = if target.is_dir() {
            std::os::windows::fs::symlink_dir(target, link)
        } else {
            std::os::windows::fs::symlink_file(target, link)
        };
        made.is_ok()
    }

    #[test]
    fn spelling_the_folder_in_other_case_follows_the_file_system() {
        let (_dir, root, file) = config();
        let guard = TranscriptGuard::new(vec![root]);
        let shouted = text(&file).replace("projects", "PROJECTS");
        let found = guard.file(&shouted);
        if RunnerOs::current().ignores_path_case() {
            assert!(found.unwrap().is_some());
        } else {
            assert_eq!(found.unwrap_err().code(), "transcript-path-invalid");
        }
    }
}
