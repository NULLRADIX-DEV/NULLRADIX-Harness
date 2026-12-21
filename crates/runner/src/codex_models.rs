//! The model list Codex keeps in the home of an account, read from its own cache file.

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use nullradix_app::usage::CodexCatalogRead;
use nullradix_domain::{CodexModel, Timestamp};
use serde::Deserialize;
use serde_json::Value;

/// The real file is about 700 KB; a bigger one is not the model list.
const MAX_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Deserialize)]
struct Cache {
    #[serde(default)]
    fetched_at: Option<String>,
    /// One value each, so an entry of a shape we do not know loses only itself.
    #[serde(default)]
    models: Vec<Value>,
}

#[derive(Deserialize)]
struct Entry {
    slug: String,
    #[serde(default)]
    display_name: Option<String>,
    #[serde(default)]
    visibility: String,
    #[serde(default)]
    default_reasoning_level: Option<String>,
    #[serde(default)]
    supported_reasoning_levels: Vec<Level>,
}

#[derive(Deserialize)]
struct Level {
    #[serde(default)]
    effort: String,
}

impl Entry {
    fn into_model(self) -> Option<CodexModel> {
        if self.visibility != "list" || self.slug.is_empty() {
            return None;
        }
        Some(CodexModel {
            name: self
                .display_name
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| self.slug.clone()),
            slug: self.slug,
            efforts: self
                .supported_reasoning_levels
                .into_iter()
                .map(|level| level.effort)
                .filter(|effort| !effort.is_empty())
                .collect(),
            default_effort: self
                .default_reasoning_level
                .filter(|level| !level.is_empty()),
        })
    }
}

/// The pickable models of a `models_cache.json` text, none when it is no such file.
fn parse(text: &str) -> Option<CodexCatalogRead> {
    let cache: Cache = serde_json::from_str(text).ok()?;
    Some(CodexCatalogRead {
        models: cache
            .models
            .into_iter()
            .filter_map(|value| serde_json::from_value::<Entry>(value).ok())
            .filter_map(Entry::into_model)
            .collect(),
        fetched_at: cache
            .fetched_at
            .as_deref()
            .and_then(Timestamp::parse_rfc3339),
    })
}

fn read(path: &Path) -> Option<CodexCatalogRead> {
    let mut text = String::new();
    File::open(path)
        .ok()?
        .take(MAX_BYTES + 1)
        .read_to_string(&mut text)
        .ok()?;
    if u64::try_from(text.len()).ok()? > MAX_BYTES {
        return None;
    }
    parse(&text)
}

/// Reads `<home>/models_cache.json`; a missing, oversized or broken file gives none.
pub(crate) async fn read_models(home: PathBuf) -> Option<CodexCatalogRead> {
    tokio::task::spawn_blocking(move || read(&home.join("models_cache.json")))
        .await
        .ok()
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    const CACHE: &str = include_str!("../../app/src/dispatch/fixtures/codex/models-cache.json");

    fn write(home: &Path, text: &str) {
        std::fs::write(home.join("models_cache.json"), text).unwrap();
    }

    #[tokio::test]
    async fn only_the_models_listed_for_picking_are_kept_in_the_order_of_the_file() {
        let home = nullradix_testkit::tempdir();
        write(home.path(), CACHE);
        let read = read_models(home.path().to_path_buf()).await.unwrap();
        let slugs: Vec<&str> = read
            .models
            .iter()
            .map(|model| model.slug.as_str())
            .collect();
        assert_eq!(slugs, ["gpt-6.2-sol", "gpt-6-luna", "gpt-bare"]);
    }

    #[tokio::test]
    async fn names_efforts_and_the_default_effort_are_mapped() {
        let home = nullradix_testkit::tempdir();
        write(home.path(), CACHE);
        let read = read_models(home.path().to_path_buf()).await.unwrap();
        assert_eq!(
            read.models[0],
            CodexModel {
                slug: String::from("gpt-6.2-sol"),
                name: String::from("GPT-6.2-Sol"),
                efforts: ["low", "medium", "high", "xhigh", "max"]
                    .map(String::from)
                    .to_vec(),
                default_effort: Some(String::from("low")),
            }
        );
        assert_eq!(read.models[1].default_effort.as_deref(), Some("medium"));
        assert!(!read.models[1].lists("max"));
        assert_eq!(
            read.fetched_at,
            Timestamp::parse_rfc3339("2026-12-21T13:52:45.084Z")
        );
    }

    #[tokio::test]
    async fn a_model_with_only_a_slug_gets_the_slug_as_name_and_no_efforts() {
        let home = nullradix_testkit::tempdir();
        write(home.path(), CACHE);
        let read = read_models(home.path().to_path_buf()).await.unwrap();
        let bare = &read.models[2];
        assert_eq!(bare.name, "gpt-bare");
        assert_eq!(bare.efforts, Vec::<String>::new());
        assert_eq!(bare.default_effort, None);
    }

    #[tokio::test]
    async fn an_entry_of_an_unknown_shape_loses_only_itself() {
        let home = nullradix_testkit::tempdir();
        let text = r#"{"models": [
            {"slug": 7, "visibility": "list"},
            {"slug": "ok", "visibility": "list"}
        ]}"#;
        write(home.path(), text);
        let read = read_models(home.path().to_path_buf()).await.unwrap();
        assert_eq!(read.models.len(), 1);
        assert_eq!(read.models[0].slug, "ok");
        assert_eq!(read.fetched_at, None);
    }

    #[tokio::test]
    async fn a_missing_file_gives_none() {
        let home = nullradix_testkit::tempdir();
        assert_eq!(read_models(home.path().to_path_buf()).await, None);
    }

    #[tokio::test]
    async fn a_file_that_is_no_json_gives_none() {
        let home = nullradix_testkit::tempdir();
        write(home.path(), "{\"models\": [");
        assert_eq!(read_models(home.path().to_path_buf()).await, None);
    }

    #[tokio::test]
    async fn a_file_over_four_mebibytes_gives_none() {
        let home = nullradix_testkit::tempdir();
        let padding = "x".repeat(usize::try_from(MAX_BYTES).unwrap());
        write(
            home.path(),
            &format!("{{\"models\": [], \"etag\": \"{padding}\"}}"),
        );
        assert_eq!(read_models(home.path().to_path_buf()).await, None);
        write(home.path(), "{\"models\": []}");
        assert!(read_models(home.path().to_path_buf()).await.is_some());
    }
}
