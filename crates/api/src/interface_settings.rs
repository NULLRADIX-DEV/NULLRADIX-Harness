//! The interface settings of the installation: look, view choices and the Claude usage switch.

use std::collections::BTreeMap;

use axum::Json;
use axum::extract::{Extension, State};
use nullradix_app::auth::{Principal, decision_needs_person};
use nullradix_app::interface_settings::{InterfaceState, null_refused, usage_needs_person};
use nullradix_domain::{
    Board, Column, Density, DoneGrouping, FontScale, Id, InterfacePatch, RailHover, SetupStep,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::auth::{AgentContext, refuse_agent, require_person};
use crate::tickets::{ColumnDto, present};
use crate::{ApiError, ApiJson, ApiState, Problem};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum DensityDto {
    Comfortable,
    Compact,
}

impl From<Density> for DensityDto {
    fn from(density: Density) -> Self {
        match density {
            Density::Comfortable => Self::Comfortable,
            Density::Compact => Self::Compact,
        }
    }
}

impl From<DensityDto> for Density {
    fn from(density: DensityDto) -> Self {
        match density {
            DensityDto::Comfortable => Self::Comfortable,
            DensityDto::Compact => Self::Compact,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum FontScaleDto {
    Small,
    Default,
    Large,
}

impl From<FontScale> for FontScaleDto {
    fn from(scale: FontScale) -> Self {
        match scale {
            FontScale::Small => Self::Small,
            FontScale::Default => Self::Default,
            FontScale::Large => Self::Large,
        }
    }
}

impl From<FontScaleDto> for FontScale {
    fn from(scale: FontScaleDto) -> Self {
        match scale {
            FontScaleDto::Small => Self::Small,
            FontScaleDto::Default => Self::Default,
            FontScaleDto::Large => Self::Large,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum DoneGroupingDto {
    Time,
    Spec,
}

impl From<DoneGrouping> for DoneGroupingDto {
    fn from(grouping: DoneGrouping) -> Self {
        match grouping {
            DoneGrouping::Time => Self::Time,
            DoneGrouping::Spec => Self::Spec,
        }
    }
}

impl From<DoneGroupingDto> for DoneGrouping {
    fn from(grouping: DoneGroupingDto) -> Self {
        match grouping {
            DoneGroupingDto::Time => Self::Time,
            DoneGroupingDto::Spec => Self::Spec,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum RailHoverDto {
    Liquid,
    Icons,
}

impl From<RailHover> for RailHoverDto {
    fn from(hover: RailHover) -> Self {
        match hover {
            RailHover::Liquid => Self::Liquid,
            RailHover::Icons => Self::Icons,
        }
    }
}

impl From<RailHoverDto> for RailHover {
    fn from(hover: RailHoverDto) -> Self {
        match hover {
            RailHoverDto::Liquid => Self::Liquid,
            RailHoverDto::Icons => Self::Icons,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum SetupStepDto {
    Account,
    Plugin,
    Board,
    Repository,
    Theme,
}

impl From<SetupStep> for SetupStepDto {
    fn from(step: SetupStep) -> Self {
        match step {
            SetupStep::Account => Self::Account,
            SetupStep::Plugin => Self::Plugin,
            SetupStep::Board => Self::Board,
            SetupStep::Repository => Self::Repository,
            SetupStep::Theme => Self::Theme,
        }
    }
}

fn column_of(column: ColumnDto) -> Column {
    match column {
        ColumnDto::Backlog => Column::Backlog,
        ColumnDto::Waiting => Column::Waiting,
        ColumnDto::InPlanning => Column::InPlanning,
        ColumnDto::Planned => Column::Planned,
        ColumnDto::InProgress => Column::InProgress,
        ColumnDto::Blocked => Column::Blocked,
        ColumnDto::Done => Column::Done,
        ColumnDto::NotNeeded => Column::NotNeeded,
    }
}

/// Every interface setting, with defaults filled in.
#[allow(
    clippy::struct_excessive_bools,
    reason = "one switch per stored setting"
)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct InterfaceSettingsDto {
    pub density: DensityDto,
    pub font_scale: FontScaleDto,
    pub hide_not_needed: bool,
    pub hide_in_planning: bool,
    pub done_grouping: DoneGroupingDto,
    /// Days after which a done card is archived; 0 never archives.
    #[schema(minimum = 0, maximum = 365)]
    pub done_archive_days: u32,
    pub rail_hover: RailHoverDto,
    /// Whether the usage route may read the Claude login and ask Anthropic; not the dispatcher.
    pub claude_usage: bool,
    /// The first start guide is hidden.
    pub setup_dismissed: bool,
    /// Guide steps the person skipped, each once, in the order saved.
    pub setup_skipped: Vec<SetupStepDto>,
    /// The plugin prompt is never shown again.
    pub plugin_prompt_dismissed: bool,
    /// Folded columns of the boards that saved a choice; the others fold `done` and `not-needed`.
    pub folded_columns: BTreeMap<Uuid, Vec<ColumnDto>>,
    /// False while nothing was ever saved.
    pub saved: bool,
}

impl From<InterfaceState> for InterfaceSettingsDto {
    fn from(state: InterfaceState) -> Self {
        let settings = state.settings;
        Self {
            density: settings.density.into(),
            font_scale: settings.font_scale.into(),
            hide_not_needed: settings.hide_not_needed,
            hide_in_planning: settings.hide_in_planning,
            done_grouping: settings.done_grouping.into(),
            done_archive_days: settings.done_archive_days,
            rail_hover: settings.rail_hover.into(),
            claude_usage: settings.claude_usage,
            setup_dismissed: settings.setup_dismissed,
            setup_skipped: settings
                .setup_skipped
                .into_iter()
                .map(SetupStepDto::from)
                .collect(),
            plugin_prompt_dismissed: settings.plugin_prompt_dismissed,
            folded_columns: settings
                .folded_columns
                .into_iter()
                .map(|(board, columns)| {
                    (
                        board.as_uuid(),
                        columns.into_iter().map(ColumnDto::from).collect(),
                    )
                })
                .collect(),
            saved: state.saved,
        }
    }
}

/// The fields to change; the others stay as they are.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PatchInterfaceSettings {
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<DensityDto>)]
    pub density: Option<Option<DensityDto>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<FontScaleDto>)]
    pub font_scale: Option<Option<FontScaleDto>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<bool>)]
    pub hide_not_needed: Option<Option<bool>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<bool>)]
    pub hide_in_planning: Option<Option<bool>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<DoneGroupingDto>)]
    pub done_grouping: Option<Option<DoneGroupingDto>>,
    /// 0 to 365; 0 never archives.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<i64>)]
    pub done_archive_days: Option<Option<i64>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<RailHoverDto>)]
    pub rail_hover: Option<Option<RailHoverDto>>,
    /// Turning it on needs the person in the app.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<bool>)]
    pub claude_usage: Option<Option<bool>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<bool>)]
    pub setup_dismissed: Option<Option<bool>>,
    /// Replaces the whole list: each step once, at most five.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<Vec<SetupStepDto>>)]
    pub setup_skipped: Option<Option<Vec<String>>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<bool>)]
    pub plugin_prompt_dismissed: Option<Option<bool>>,
    /// The boards named here replace their folded columns; the others stay.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<BTreeMap<Uuid, Vec<ColumnDto>>>)]
    pub folded_columns: Option<Option<BTreeMap<Uuid, Vec<ColumnDto>>>>,
}

impl PatchInterfaceSettings {
    /// The fields sent as `null`.
    fn nulls(&self) -> Vec<&'static str> {
        [
            (
                "density",
                self.density.as_ref().is_some_and(Option::is_none),
            ),
            (
                "fontScale",
                self.font_scale.as_ref().is_some_and(Option::is_none),
            ),
            (
                "hideNotNeeded",
                self.hide_not_needed.as_ref().is_some_and(Option::is_none),
            ),
            (
                "hideInPlanning",
                self.hide_in_planning.as_ref().is_some_and(Option::is_none),
            ),
            (
                "doneGrouping",
                self.done_grouping.as_ref().is_some_and(Option::is_none),
            ),
            (
                "doneArchiveDays",
                self.done_archive_days.as_ref().is_some_and(Option::is_none),
            ),
            (
                "railHover",
                self.rail_hover.as_ref().is_some_and(Option::is_none),
            ),
            (
                "claudeUsage",
                self.claude_usage.as_ref().is_some_and(Option::is_none),
            ),
            (
                "setupDismissed",
                self.setup_dismissed.as_ref().is_some_and(Option::is_none),
            ),
            (
                "setupSkipped",
                self.setup_skipped.as_ref().is_some_and(Option::is_none),
            ),
            (
                "pluginPromptDismissed",
                self.plugin_prompt_dismissed
                    .as_ref()
                    .is_some_and(Option::is_none),
            ),
            (
                "foldedColumns",
                self.folded_columns.as_ref().is_some_and(Option::is_none),
            ),
        ]
        .into_iter()
        .filter_map(|(field, null)| null.then_some(field))
        .collect()
    }

    fn into_patch(self) -> InterfacePatch {
        InterfacePatch {
            density: self.density.flatten().map(Into::into),
            font_scale: self.font_scale.flatten().map(Into::into),
            hide_not_needed: self.hide_not_needed.flatten(),
            hide_in_planning: self.hide_in_planning.flatten(),
            done_grouping: self.done_grouping.flatten().map(Into::into),
            done_archive_days: self.done_archive_days.flatten(),
            rail_hover: self.rail_hover.flatten().map(Into::into),
            claude_usage: self.claude_usage.flatten(),
            setup_dismissed: self.setup_dismissed.flatten(),
            setup_skipped: self.setup_skipped.flatten(),
            plugin_prompt_dismissed: self.plugin_prompt_dismissed.flatten(),
            folded_columns: self.folded_columns.flatten().map(|boards| {
                boards
                    .into_iter()
                    .map(|(board, columns)| {
                        (
                            Id::<Board>::from_uuid(board),
                            columns.into_iter().map(column_of).collect(),
                        )
                    })
                    .collect()
            }),
        }
    }
}

#[utoipa::path(
    get,
    path = "/settings/interface",
    tag = "settings",
    responses((status = 200, body = InterfaceSettingsDto), (status = 401, body = Problem))
)]
pub(crate) async fn interface_settings(
    State(state): State<ApiState>,
) -> Result<Json<InterfaceSettingsDto>, ApiError> {
    Ok(Json(state.interface_settings.get().await?.into()))
}

#[utoipa::path(
    patch,
    path = "/settings/interface",
    tag = "settings",
    request_body = PatchInterfaceSettings,
    responses(
        (status = 200, description = "The whole saved state", body = InterfaceSettingsDto),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person` for a run or session of an agent; `claude-usage-needs-person` for a token turning the usage on", body = Problem),
        (status = 422, description = "`settings-invalid`: a field is null, out of range, names a board that does not exist or lists an unknown or repeated guide step", body = Problem),
    )
)]
pub(crate) async fn patch_interface_settings(
    State(state): State<ApiState>,
    Extension(principal): Extension<Principal>,
    Extension(context): Extension<AgentContext>,
    ApiJson(body): ApiJson<PatchInterfaceSettings>,
) -> Result<Json<InterfaceSettingsDto>, ApiError> {
    refuse_agent(context, || {
        decision_needs_person("changing the interface settings")
    })?;
    let nulls = body.nulls();
    if !nulls.is_empty() {
        return Err(null_refused(&nulls).into());
    }
    if body.claude_usage == Some(Some(true)) {
        require_person(&principal, context, usage_needs_person)?;
    }
    let saved = state.interface_settings.patch(&body.into_patch()).await?;
    Ok(Json(saved.into()))
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::{Request, header};
    use nullradix_app::{Entity, interface_settings::INTERFACE_FEED_ID};
    use serde_json::{Value, json};

    use crate::tests::{
        TestApi, as_person, bearer, in_run, in_session, local, open_session, send, test_api,
    };

    const PATH: &str = "/api/v1/settings/interface";

    async fn get(api: &TestApi) -> Value {
        let request = bearer(Request::get(PATH), &api.token)
            .body(Body::empty())
            .unwrap();
        let (status, _, json) = send(&api.router, request).await;
        assert_eq!(status, 200, "{json}");
        json
    }

    /// A token patching, as the CLI or a script does.
    async fn patch(api: &TestApi, body: &Value) -> (u16, Value) {
        let request = bearer(Request::patch(PATH), &api.token)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let (status, _, json) = send(&api.router, request).await;
        (status.as_u16(), json)
    }

    /// The person in the browser.
    async fn person_patch(api: &TestApi, body: &Value) -> (u16, Value) {
        let cookie = open_session(api).await;
        let request = as_person(Request::patch(PATH), &cookie)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let (status, _, json) = send(&api.router, request).await;
        (status.as_u16(), json)
    }

    fn defaults() -> Value {
        json!({
            "density": "comfortable", "fontScale": "default", "hideNotNeeded": false,
            "hideInPlanning": false, "doneGrouping": "time", "doneArchiveDays": 0,
            "railHover": "liquid", "claudeUsage": false, "setupDismissed": false,
            "setupSkipped": [], "pluginPromptDismissed": false, "foldedColumns": {}, "saved": false
        })
    }

    #[tokio::test]
    async fn nothing_saved_answers_every_default_and_says_it_is_not_saved() {
        let api = test_api().await;
        assert_eq!(get(&api).await, defaults());
    }

    #[tokio::test]
    async fn a_patch_answers_the_whole_saved_state_and_keeps_the_other_fields() {
        let api = test_api().await;
        let (status, first) = patch(
            &api,
            &json!({ "density": "compact", "doneArchiveDays": 14 }),
        )
        .await;
        assert_eq!(status, 200, "{first}");
        let mut expected = defaults();
        expected["density"] = json!("compact");
        expected["doneArchiveDays"] = json!(14);
        expected["saved"] = json!(true);
        assert_eq!(first, expected);
        let (_, second) = patch(&api, &json!({ "fontScale": "large", "railHover": "icons" })).await;
        expected["fontScale"] = json!("large");
        expected["railHover"] = json!("icons");
        assert_eq!(second, expected);
        assert_eq!(get(&api).await, expected);
    }

    #[tokio::test]
    async fn folded_columns_are_saved_per_board_and_a_missing_board_is_refused() {
        let api = test_api().await;
        let project = api.projects.create("ARC", "Arches").await.unwrap();
        let board = api
            .boards
            .create(project.id(), "Main", &api.person)
            .await
            .unwrap()
            .board;
        let id = board.id().as_uuid().to_string();
        let (status, saved) = patch(
            &api,
            &json!({ "foldedColumns": { id.clone(): ["blocked", "done"] } }),
        )
        .await;
        assert_eq!(status, 200, "{saved}");
        assert_eq!(
            saved["foldedColumns"],
            json!({ id.clone(): ["blocked", "done"] })
        );
        let (status, problem) = patch(
            &api,
            &json!({ "foldedColumns": { "00000000-0000-0000-0000-000000000063": ["done"] } }),
        )
        .await;
        assert_eq!(
            (status, &problem["code"]),
            (422, &json!("settings-invalid"))
        );
        let (status, problem) =
            patch(&api, &json!({ "foldedColumns": { id: ["done", "done"] } })).await;
        assert_eq!(
            (status, &problem["code"]),
            (422, &json!("settings-invalid"))
        );
    }

    #[tokio::test]
    async fn a_body_that_is_not_valid_is_refused_and_nothing_is_saved() {
        let api = test_api().await;
        for body in [
            json!({ "unknown": 1 }),
            json!({ "density": "huge" }),
            json!({ "fontScale": 3 }),
            json!({ "hideNotNeeded": "yes" }),
            json!({ "doneArchiveDays": 366 }),
            json!({ "doneArchiveDays": -1 }),
            json!({ "doneArchiveDays": 1.5 }),
            json!({ "setupDismissed": "yes" }),
            json!({ "pluginPromptDismissed": 1 }),
            json!({ "setupSkipped": "theme" }),
            json!({ "setupSkipped": [1] }),
            json!({ "saved": true }),
        ] {
            let (status, problem) = patch(&api, &body).await;
            assert_eq!(status, 422, "{body} {problem}");
        }
        assert_eq!(get(&api).await, defaults());
    }

    #[tokio::test]
    async fn the_setup_fields_are_saved_and_a_bad_list_names_setup_skipped() {
        let api = test_api().await;
        let (status, saved) = patch(
            &api,
            &json!({
                "setupDismissed": true, "pluginPromptDismissed": true,
                "setupSkipped": ["theme", "board"]
            }),
        )
        .await;
        assert_eq!(status, 200, "{saved}");
        assert_eq!(saved["setupSkipped"], json!(["theme", "board"]));
        assert_eq!(saved["setupDismissed"], true);
        assert_eq!(saved["pluginPromptDismissed"], true);
        let (_, cleared) = patch(&api, &json!({ "setupSkipped": [] })).await;
        assert_eq!(cleared["setupSkipped"], json!([]));
        assert_eq!(cleared["setupDismissed"], true, "the other fields stay");
        let six = json!([
            "account",
            "plugin",
            "board",
            "repository",
            "theme",
            "account"
        ]);
        for list in [json!(["plugin", "plugin"]), six] {
            let (status, problem) = patch(&api, &json!({ "setupSkipped": list })).await;
            assert_eq!(
                (status, &problem["code"]),
                (422, &json!("settings-invalid")),
                "{list}"
            );
            assert_eq!(problem["errors"][0]["field"], "setupSkipped", "{list}");
        }
        assert_eq!(get(&api).await["setupSkipped"], json!([]));
    }

    #[tokio::test]
    async fn the_setup_fields_enter_the_change_feed_as_a_setting() {
        let api = test_api().await;
        let settings = |api: &TestApi| {
            let feed = api.changes.clone();
            async move {
                feed.changes_since(0, 1000)
                    .await
                    .unwrap()
                    .into_iter()
                    .filter(|change| change.entity == Entity::Setting)
                    .filter(|change| change.entity_id == INTERFACE_FEED_ID)
                    .count()
            }
        };
        // the first save records a change whatever it holds, so it is the baseline
        patch(&api, &json!({ "density": "compact" })).await;
        let base = settings(&api).await;
        patch(&api, &json!({ "setupDismissed": true })).await;
        assert_eq!(settings(&api).await, base + 1);
        patch(&api, &json!({ "setupSkipped": ["theme"] })).await;
        assert_eq!(settings(&api).await, base + 2);
        patch(&api, &json!({ "setupSkipped": ["theme"] })).await;
        assert_eq!(settings(&api).await, base + 2, "nothing changed");
        patch(&api, &json!({ "pluginPromptDismissed": true })).await;
        assert_eq!(settings(&api).await, base + 3);
    }

    #[tokio::test]
    async fn a_range_error_is_a_settings_invalid_naming_the_field() {
        let api = test_api().await;
        let (status, problem) = patch(&api, &json!({ "doneArchiveDays": 366 })).await;
        assert_eq!(
            (status, &problem["code"]),
            (422, &json!("settings-invalid"))
        );
        assert_eq!(problem["errors"][0]["field"], "doneArchiveDays");
    }

    #[tokio::test]
    async fn a_present_null_is_refused_for_every_field_and_an_absent_one_is_fine() {
        let api = test_api().await;
        for field in [
            "density",
            "fontScale",
            "hideNotNeeded",
            "hideInPlanning",
            "doneGrouping",
            "doneArchiveDays",
            "railHover",
            "claudeUsage",
            "setupDismissed",
            "setupSkipped",
            "pluginPromptDismissed",
            "foldedColumns",
        ] {
            let (status, problem) = patch(&api, &json!({ field: null })).await;
            assert_eq!(status, 422, "{field} {problem}");
            assert_eq!(problem["code"], "settings-invalid", "{field}");
            assert_eq!(problem["errors"][0]["field"], field);
        }
        let (status, problem) = patch(&api, &json!({ "density": null, "railHover": null })).await;
        assert_eq!(status, 422);
        assert_eq!(problem["errors"].as_array().unwrap().len(), 2);
        assert_eq!(get(&api).await, defaults());
        let (status, _) = patch(&api, &json!({})).await;
        assert_eq!(status, 200, "an empty patch leaves everything out");
    }

    #[tokio::test]
    async fn a_run_or_a_session_of_an_agent_may_not_change_anything() {
        let api = test_api().await;
        let cookie = open_session(&api).await;
        let bodies = [
            json!({ "density": "compact" }),
            json!({ "setupDismissed": true }),
            json!({ "setupSkipped": ["theme"] }),
            json!({ "pluginPromptDismissed": true }),
        ];
        for mark in [in_run, in_session] {
            for body in &bodies {
                let request = mark(as_person(Request::patch(PATH), &cookie))
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap();
                let (status, _, problem) = send(&api.router, request).await;
                assert_eq!(status, 403, "{body}");
                assert_eq!(problem["code"], "decision-needs-person", "{body}");
            }
        }
        assert_eq!(get(&api).await, defaults());
    }

    #[tokio::test]
    async fn only_the_person_turns_the_usage_on_and_a_token_only_off() {
        let api = test_api().await;
        let on = json!({ "claudeUsage": true });
        let (status, problem) = patch(&api, &on).await;
        assert_eq!(
            (status, &problem["code"]),
            (403, &json!("claude-usage-needs-person"))
        );
        assert_eq!(get(&api).await["claudeUsage"], false);

        let (status, set) = person_patch(&api, &on).await;
        assert_eq!((status, &set["claudeUsage"]), (200, &json!(true)));
        // a token may turn it off, and may change other fields while it is on
        let (status, other) = patch(&api, &json!({ "density": "compact" })).await;
        assert_eq!((status, &other["claudeUsage"]), (200, &json!(true)));
        let (status, set) = patch(&api, &json!({ "claudeUsage": false })).await;
        assert_eq!((status, &set["claudeUsage"]), (200, &json!(false)));
    }

    #[tokio::test]
    async fn a_change_enters_the_change_feed_once_and_an_equal_patch_does_not() {
        let api = test_api().await;
        let settings = |api: &TestApi| {
            let feed = api.changes.clone();
            async move {
                feed.changes_since(0, 1000)
                    .await
                    .unwrap()
                    .into_iter()
                    .filter(|change| change.entity == Entity::Setting)
                    .filter(|change| change.entity_id == INTERFACE_FEED_ID)
                    .count()
            }
        };
        assert_eq!(settings(&api).await, 0);
        patch(&api, &json!({ "density": "compact" })).await;
        assert_eq!(settings(&api).await, 1);
        patch(&api, &json!({ "density": "compact" })).await;
        assert_eq!(settings(&api).await, 1, "nothing changed");
        patch(&api, &json!({ "density": "comfortable" })).await;
        assert_eq!(settings(&api).await, 2);
    }

    #[tokio::test]
    async fn an_empty_patch_saves_nothing_so_the_settings_stay_unsaved() {
        let api = test_api().await;
        for body in [json!({}), json!({ "foldedColumns": {} })] {
            let (status, answer) = patch(&api, &body).await;
            assert_eq!(status, 200, "{body}");
            assert_eq!(answer, defaults(), "{body}");
            assert_eq!(get(&api).await["saved"], false, "{body}");
        }
        let feed = api.changes.changes_since(0, 1000).await.unwrap();
        assert!(feed.iter().all(|change| change.entity != Entity::Setting));
        // a field left at its default is a choice and does save
        let (_, answer) = patch(&api, &json!({ "density": "comfortable" })).await;
        assert_eq!(answer["saved"], true);
    }

    #[tokio::test]
    async fn the_settings_need_a_login() {
        let api = test_api().await;
        let request = local(Request::get(PATH)).body(Body::empty()).unwrap();
        let (status, _, _) = send(&api.router, request).await;
        assert_eq!(status, 401);
    }
}
