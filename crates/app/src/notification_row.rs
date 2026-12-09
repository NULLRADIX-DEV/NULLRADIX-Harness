//! The JSON of the notification settings row.

use nullradix_domain::{
    DiscordSettings, LocalMinute, NotificationEvent, NotificationSettings, NtfySettings,
    QuietHours, TelegramSettings, is_chat_id, is_ntfy_server, is_ntfy_topic, parse_events,
};
use serde_json::{Map, Value, json};

/// The settings as the stored JSON object.
pub(crate) fn to_value(settings: &NotificationSettings) -> Value {
    let names = |events: &[NotificationEvent]| -> Vec<&'static str> {
        events.iter().map(|event| event.as_str()).collect()
    };
    json!({
        "delivery": settings.delivery.as_str(),
        "heroImage": settings.hero_image,
        "events": names(&settings.events),
        "quietHours": {
            "enabled": settings.quiet_hours.enabled,
            "from": settings.quiet_hours.from.text(),
            "to": settings.quiet_hours.to.text(),
        },
        "ntfy": {
            "enabled": settings.ntfy.enabled,
            "server": settings.ntfy.server,
            "topic": settings.ntfy.topic,
            "events": names(&settings.ntfy.events),
        },
        "telegram": {
            "enabled": settings.telegram.enabled,
            "chatId": settings.telegram.chat_id,
            "events": names(&settings.telegram.events),
        },
        "discord": {
            "enabled": settings.discord.enabled,
            "events": names(&settings.discord.events),
        },
    })
}

/// Reads the stored object: a missing field is its default, an invalid one is too and is named.
pub(crate) fn normalize(stored: &Value) -> (NotificationSettings, Vec<&'static str>) {
    let mut names = Vec::new();
    let reset = &mut names;
    let Value::Object(root) = stored else {
        return (NotificationSettings::default(), vec!["row"]);
    };
    let defaults = NotificationSettings::default();
    let delivery = read(
        reset,
        root,
        "delivery",
        "delivery",
        defaults.delivery,
        |value| value.as_str()?.parse().ok(),
    );
    let hero_image = read(
        reset,
        root,
        "heroImage",
        "heroImage",
        defaults.hero_image,
        Value::as_bool,
    );
    let events = read(reset, root, "events", "events", defaults.events, event_list);

    let quiet_hours = quiet_hours_of(reset, root);
    let ntfy = ntfy_of(reset, root);
    let telegram = telegram_of(reset, root);
    let discord = discord_of(reset, root);
    (
        NotificationSettings {
            delivery,
            hero_image,
            events,
            quiet_hours,
            ntfy,
            telegram,
            discord,
        },
        names,
    )
}

fn quiet_hours_of(reset: &mut Vec<&'static str>, root: &Map<String, Value>) -> QuietHours {
    let empty = Map::new();
    let quiet = object(reset, root, "quietHours").unwrap_or(&empty);
    let quiet_defaults = QuietHours::default();
    let mut quiet_hours = QuietHours {
        enabled: read(
            reset,
            quiet,
            "enabled",
            "quietHours.enabled",
            quiet_defaults.enabled,
            Value::as_bool,
        ),
        from: read(
            reset,
            quiet,
            "from",
            "quietHours.from",
            quiet_defaults.from,
            minute,
        ),
        to: read(
            reset,
            quiet,
            "to",
            "quietHours.to",
            quiet_defaults.to,
            minute,
        ),
    };
    if quiet_hours.from == quiet_hours.to {
        reset.push("quietHours");
        quiet_hours = QuietHours {
            enabled: quiet_hours.enabled,
            ..quiet_defaults
        };
    }
    quiet_hours
}

fn ntfy_of(reset: &mut Vec<&'static str>, root: &Map<String, Value>) -> NtfySettings {
    let defaults = NtfySettings::default();
    let empty = Map::new();
    let ntfy_map = object(reset, root, "ntfy").unwrap_or(&empty);
    NtfySettings {
        enabled: read(
            reset,
            ntfy_map,
            "enabled",
            "ntfy.enabled",
            defaults.enabled,
            Value::as_bool,
        ),
        server: read(
            reset,
            ntfy_map,
            "server",
            "ntfy.server",
            defaults.server,
            |value| {
                value
                    .as_str()
                    .filter(|server| is_ntfy_server(server))
                    .map(str::to_owned)
            },
        ),
        topic: read(
            reset,
            ntfy_map,
            "topic",
            "ntfy.topic",
            defaults.topic,
            |value| {
                value
                    .as_str()
                    .filter(|topic| is_ntfy_topic(topic))
                    .map(str::to_owned)
            },
        ),
        events: read(
            reset,
            ntfy_map,
            "events",
            "ntfy.events",
            defaults.events,
            event_list,
        ),
    }
}

fn telegram_of(reset: &mut Vec<&'static str>, root: &Map<String, Value>) -> TelegramSettings {
    let defaults = TelegramSettings::default();
    let empty = Map::new();
    let telegram_map = object(reset, root, "telegram").unwrap_or(&empty);
    TelegramSettings {
        enabled: read(
            reset,
            telegram_map,
            "enabled",
            "telegram.enabled",
            defaults.enabled,
            Value::as_bool,
        ),
        chat_id: read(
            reset,
            telegram_map,
            "chatId",
            "telegram.chatId",
            defaults.chat_id,
            |value| {
                value
                    .as_str()
                    .filter(|id| is_chat_id(id))
                    .map(str::to_owned)
            },
        ),
        events: read(
            reset,
            telegram_map,
            "events",
            "telegram.events",
            defaults.events,
            event_list,
        ),
    }
}

fn discord_of(reset: &mut Vec<&'static str>, root: &Map<String, Value>) -> DiscordSettings {
    let defaults = DiscordSettings::default();
    let empty = Map::new();
    let discord_map = object(reset, root, "discord").unwrap_or(&empty);
    DiscordSettings {
        enabled: read(
            reset,
            discord_map,
            "enabled",
            "discord.enabled",
            defaults.enabled,
            Value::as_bool,
        ),
        events: read(
            reset,
            discord_map,
            "events",
            "discord.events",
            defaults.events,
            event_list,
        ),
    }
}

/// The value of `key`; a missing one is `default`, an invalid one is `default` and named.
fn read<T>(
    reset: &mut Vec<&'static str>,
    map: &Map<String, Value>,
    key: &str,
    path: &'static str,
    default: T,
    parse: impl FnOnce(&Value) -> Option<T>,
) -> T {
    match map.get(key) {
        None => default,
        Some(value) => parse(value).unwrap_or_else(|| {
            reset.push(path);
            default
        }),
    }
}

/// The nested object under `key`; one that is not an object is named and read as missing.
fn object<'a>(
    reset: &mut Vec<&'static str>,
    map: &'a Map<String, Value>,
    key: &'static str,
) -> Option<&'a Map<String, Value>> {
    match map.get(key) {
        None => None,
        Some(Value::Object(inner)) => Some(inner),
        Some(_) => {
            reset.push(key);
            None
        }
    }
}

fn event_list(value: &Value) -> Option<Vec<NotificationEvent>> {
    let ids = value
        .as_array()?
        .iter()
        .map(Value::as_str)
        .collect::<Option<Vec<_>>>()?;
    parse_events(ids)
}

fn minute(value: &Value) -> Option<LocalMinute> {
    LocalMinute::parse(value.as_str()?)
}

#[cfg(test)]
mod tests {
    use nullradix_domain::{Delivery, NotificationEvent as Event};

    use super::*;

    fn all_set() -> NotificationSettings {
        NotificationSettings {
            delivery: Delivery::Browser,
            hero_image: true,
            events: vec![Event::Question, Event::Budget],
            quiet_hours: QuietHours {
                enabled: true,
                from: LocalMinute::parse("23:15").unwrap(),
                to: LocalMinute::parse("06:45").unwrap(),
            },
            ntfy: NtfySettings {
                enabled: true,
                server: String::from("http://[::1]:8080/ntfy"),
                topic: String::from("alerts_1"),
                events: vec![Event::Merged],
            },
            telegram: TelegramSettings {
                enabled: true,
                chat_id: String::from("-1001234567890"),
                events: Vec::new(),
            },
            discord: DiscordSettings {
                enabled: true,
                events: vec![Event::Review, Event::Paused],
            },
        }
    }

    #[test]
    fn stored_settings_read_back_as_written() {
        for settings in [all_set(), NotificationSettings::default()] {
            let (read, reset) = normalize(&to_value(&settings));
            assert_eq!(read, settings);
            assert_eq!(reset, Vec::<&str>::new());
        }
    }

    #[test]
    fn a_row_with_missing_fields_reads_as_defaults_without_naming_any() {
        for text in [
            "{}",
            r#"{"ntfy": {}, "quietHours": {}}"#,
            r#"{"extra": 1, "ntfy": {"unknown": true}}"#,
        ] {
            let stored: Value = serde_json::from_str(text).unwrap();
            let (read, reset) = normalize(&stored);
            assert_eq!(read, NotificationSettings::default(), "{text}");
            assert_eq!(reset, Vec::<&str>::new(), "{text}");
        }
    }

    #[test]
    fn a_bad_field_reads_as_its_default_and_is_named_while_its_neighbours_stay() {
        let stored = json!({
            "delivery": "carrier-pigeon",
            "heroImage": "yes",
            "events": ["question", "sideways"],
            "quietHours": { "enabled": true, "from": "25:00", "to": "06:00" },
            "ntfy": {
                "enabled": true, "server": "ftp://x", "topic": "a b", "events": ["review", "review"]
            },
            "telegram": { "enabled": 1, "chatId": "12a", "events": [3] },
            "discord": { "enabled": true, "events": "all" },
        });
        let (read, reset) = normalize(&stored);
        let defaults = NotificationSettings::default();
        assert_eq!(
            reset,
            [
                "delivery",
                "heroImage",
                "events",
                "quietHours.from",
                "ntfy.server",
                "ntfy.topic",
                "ntfy.events",
                "telegram.enabled",
                "telegram.chatId",
                "telegram.events",
                "discord.events",
            ]
        );
        assert_eq!(read.delivery, defaults.delivery);
        assert_eq!(read.events, defaults.events);
        assert!(read.quiet_hours.enabled, "a valid neighbour stays");
        assert_eq!(read.quiet_hours.from, defaults.quiet_hours.from);
        assert_eq!(read.quiet_hours.to.text(), "06:00");
        assert!(read.ntfy.enabled);
        assert_eq!(read.ntfy.server, defaults.ntfy.server);
        assert_eq!(read.telegram, defaults.telegram);
        assert!(read.discord.enabled);
        assert_eq!(read.discord.events, defaults.discord.events);
    }

    #[test]
    fn a_stored_row_or_group_of_the_wrong_shape_is_named_whole() {
        for junk in [json!([]), json!(null), json!(7), json!("{}")] {
            let (read, reset) = normalize(&junk);
            assert_eq!(read, NotificationSettings::default(), "{junk}");
            assert_eq!(reset, ["row"], "{junk}");
        }
        let stored = json!({ "quietHours": "night", "ntfy": [], "telegram": 3, "discord": null });
        let (read, reset) = normalize(&stored);
        assert_eq!(read, NotificationSettings::default());
        assert_eq!(reset, ["quietHours", "ntfy", "telegram", "discord"]);
    }

    #[test]
    fn stored_quiet_hours_that_are_equal_read_as_the_default_window_and_keep_the_switch() {
        let stored = json!({ "quietHours": { "enabled": true, "from": "10:00", "to": "10:00" } });
        let (read, reset) = normalize(&stored);
        assert_eq!(reset, ["quietHours"]);
        assert!(read.quiet_hours.enabled);
        assert_eq!(
            read.quiet_hours,
            QuietHours {
                enabled: true,
                ..QuietHours::default()
            }
        );
        // a valid end next to a bad one can fall equal to the other
        let stored = json!({ "quietHours": { "from": "07:00", "to": "nope" } });
        let (read, reset) = normalize(&stored);
        assert_eq!(reset, ["quietHours.to", "quietHours"]);
        assert_eq!(read.quiet_hours, QuietHours::default());
    }

    #[test]
    fn a_stored_event_list_is_read_in_table_order_and_one_with_a_stranger_is_reset() {
        let stored = json!({ "events": ["budget", "question", "session-ready"] });
        let (read, reset) = normalize(&stored);
        assert_eq!(
            read.events,
            [Event::SessionReady, Event::Question, Event::Budget]
        );
        assert_eq!(reset, Vec::<&str>::new());
        let stored = json!({ "events": [] });
        assert_eq!(normalize(&stored).0.events, []);
    }
}
