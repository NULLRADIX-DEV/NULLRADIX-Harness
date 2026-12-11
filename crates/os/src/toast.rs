//! A desktop notification: a Windows toast, `notify-send` on Linux, `osascript` on macOS.

#[cfg(any(windows, test))]
use std::fmt::Write as _;
use std::io;
#[cfg(any(windows, test))]
use std::path::Path;
use std::path::PathBuf;
use std::time::Duration;

use crate::command;

const LIMIT: Duration = Duration::from_secs(20);
const TITLE_MAX: usize = 100;
#[cfg(any(windows, test))]
const LINE_MAX: usize = 200;
#[cfg(any(not(windows), test))]
const BODY_MAX: usize = 400;
#[cfg(any(windows, test))]
const LINK_MAX: usize = 320;
/// A toast tag holds 64 characters at most.
#[cfg(any(windows, test))]
const TAG_MAX: usize = 64;
/// The only links a click may open: those of the desktop app.
#[cfg(any(windows, test))]
const LINK_SCHEME: &str = "nullradix://";
#[cfg(any(windows, test))]
const XML_VAR: &str = "NULLRADIX_TOAST_XML";
#[cfg(any(windows, test))]
const TAG_VAR: &str = "NULLRADIX_TOAST_TAG";
#[cfg(any(windows, test))]
const APP_VAR: &str = "NULLRADIX_TOAST_APP";
#[cfg(any(windows, test))]
const URGENT_SOUND: &str = "Notification.Reminder";
#[cfg(any(windows, test))]
const DEFAULT_SOUND: &str = "Notification.Default";

/// Reads the toast from the environment, never from source; no app id means PowerShell's.
#[cfg(any(windows, test))]
const WINDOWS_SCRIPT: &str = r"$ErrorActionPreference = 'Stop'
try {
  [Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null
  [Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime] | Out-Null
  $xml = New-Object Windows.Data.Xml.Dom.XmlDocument
  $xml.LoadXml($env:NULLRADIX_TOAST_XML)
  $toast = [Windows.UI.Notifications.ToastNotification]::new($xml)
  if ($env:NULLRADIX_TOAST_TAG) { $toast.Tag = $env:NULLRADIX_TOAST_TAG }
  $toast.Group = 'nullradix'
  $app = $env:NULLRADIX_TOAST_APP
  if (-not $app) { $app = '{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\WindowsPowerShell\v1.0\powershell.exe' }
  [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier($app).Show($toast)
} catch {
  exit 1
}
";

/// What a toast says and shows; the Windows toast uses all of it, other systems title and body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToastSpec {
    pub title: String,
    pub line1: String,
    pub line2: String,
    /// A click on the toast opens it; only a link of the desktop app counts.
    pub link: Option<String>,
    /// The label of the one button; it needs a link as well.
    pub action: Option<&'static str>,
    pub logo: Option<PathBuf>,
    pub hero: Option<PathBuf>,
    /// An urgent toast plays the reminder sound.
    pub urgent: bool,
    /// A newer toast with the same tag replaces the older one.
    pub tag: String,
}

impl ToastSpec {
    /// A toast of two lines without links or images.
    #[must_use]
    pub fn plain(title: &str, line1: &str, line2: &str) -> Self {
        Self {
            title: title.to_owned(),
            line1: line1.to_owned(),
            line2: line2.to_owned(),
            link: None,
            action: None,
            logo: None,
            hero: None,
            urgent: false,
            tag: String::new(),
        }
    }
}

/// Shows a toast and waits until the system took it; `app_id` names the sender on Windows.
pub fn show_toast(spec: &ToastSpec, app_id: Option<&str>) -> io::Result<()> {
    check(&platform_call(spec, app_id)?)
}

/// Tells Windows the name and icon of the app a toast comes from, for this user only.
#[cfg(windows)]
pub fn register_toast_app(id: &str, display_name: &str, icon: &Path) -> io::Result<()> {
    if !valid_app_id(id) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the toast app id has characters a registry key must not have",
        ));
    }
    let key = format!(r"Software\Classes\AppUserModelId\{id}");
    crate::windows::registry_write_string(&key, "DisplayName", display_name, false)?;
    crate::windows::registry_write_string(&key, "IconUri", &toast_path(icon), false)
}

/// Letters, digits, dots and dashes: no path separator reaches the registry key.
#[cfg(any(windows, test))]
fn valid_app_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'))
}

/// A link of the desktop app, short and without spaces, quotes or controls.
#[cfg(any(windows, test))]
fn usable_link(link: &str) -> bool {
    link.starts_with(LINK_SCHEME)
        && link.len() <= LINK_MAX
        && link
            .chars()
            .all(|c| c.is_ascii_graphic() && !matches!(c, '"' | '\'' | '<' | '>' | '`'))
}

fn check(reply: &command::Reply) -> io::Result<()> {
    if reply.success {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "the notification helper failed: {}",
            reply.stderr.trim()
        )))
    }
}

/// The toast as Windows takes it; the texts and the paths are escaped, the link is checked.
#[cfg(any(windows, test))]
fn toast_xml(spec: &ToastSpec) -> String {
    let link = spec.link.as_deref().filter(|link| usable_link(link));
    let mut xml = String::from("<toast");
    if let Some(link) = link {
        let _ = write!(
            xml,
            " launch=\"{}\" activationType=\"protocol\"",
            escape(link)
        );
    }
    xml.push_str("><visual><binding template=\"ToastGeneric\">");
    for (placement, image) in [("appLogoOverride", &spec.logo), ("hero", &spec.hero)] {
        if let Some(path) = image {
            let _ = write!(
                xml,
                "<image placement=\"{placement}\" src=\"{}\"/>",
                escape(&toast_path(path))
            );
        }
    }
    for (text, max) in [
        (&spec.title, TITLE_MAX),
        (&spec.line1, LINE_MAX),
        (&spec.line2, LINE_MAX),
    ] {
        let _ = write!(xml, "<text>{}</text>", escape(&clean(text, max)));
    }
    xml.push_str("</binding></visual>");
    if let (Some(link), Some(label)) = (link, spec.action) {
        let _ = write!(
            xml,
            "<actions><action content=\"{}\" arguments=\"{}\" activationType=\"protocol\"/></actions>",
            escape(label),
            escape(link)
        );
    }
    let sound = if spec.urgent {
        URGENT_SOUND
    } else {
        DEFAULT_SOUND
    };
    let _ = write!(xml, "<audio src=\"ms-winsoundevent:{sound}\"/></toast>");
    xml
}

/// Text for element content and attribute values.
#[cfg(any(windows, test))]
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars().filter(|c| xml_allows(*c)) {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}

/// Whether XML 1.0 takes the character; `LoadXml` throws on controls and noncharacters.
#[cfg(any(windows, test))]
fn xml_allows(c: char) -> bool {
    let code = u32::from(c);
    !c.is_control() && !(0xFDD0..=0xFDEF).contains(&code) && code & 0xFFFE != 0xFFFE
}

/// A path as a toast image source: Windows shows no text at all for a `\\?\` path.
#[cfg(any(windows, test))]
fn toast_path(path: &Path) -> String {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{rest}");
    }
    text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned()
}

/// The tag without controls, cut to what a toast takes.
#[cfg(any(windows, test))]
fn clean_tag(tag: &str) -> String {
    tag.chars()
        .filter(|c| !c.is_control())
        .take(TAG_MAX)
        .collect()
}

/// Both lines for a system without styled toasts, an empty one left out.
#[cfg(any(not(windows), test))]
fn plain_body(spec: &ToastSpec) -> String {
    [spec.line1.as_str(), spec.line2.as_str()]
        .into_iter()
        .filter(|line| !line.trim().is_empty())
        .collect::<Vec<_>>()
        .join(" - ")
}

#[cfg(windows)]
fn platform_call(spec: &ToastSpec, app_id: Option<&str>) -> io::Result<command::Reply> {
    let args = windows_args();
    command::run_env(
        "powershell",
        &args,
        &[
            (XML_VAR, toast_xml(spec).as_str()),
            (TAG_VAR, clean_tag(&spec.tag).as_str()),
            (APP_VAR, app_id.unwrap_or("")),
        ],
        None,
        LIMIT,
    )
}

#[cfg(target_os = "macos")]
fn platform_call(spec: &ToastSpec, _app_id: Option<&str>) -> io::Result<command::Reply> {
    let (title, body) = plain_text(spec);
    command::run("osascript", &macos_args(&title, &body), None, LIMIT)
}

#[cfg(not(any(windows, target_os = "macos")))]
fn platform_call(spec: &ToastSpec, _app_id: Option<&str>) -> io::Result<command::Reply> {
    let (title, body) = plain_text(spec);
    command::run("notify-send", &linux_args(&title, &body), None, LIMIT)
}

#[cfg(not(windows))]
fn plain_text(spec: &ToastSpec) -> (String, String) {
    (
        clean(&spec.title, TITLE_MAX),
        clean(&plain_body(spec), BODY_MAX),
    )
}

/// One line without control characters, cut to `max` characters.
fn clean(text: &str, max: usize) -> String {
    let line: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let line = line.trim();
    if line.chars().count() <= max {
        return line.to_owned();
    }
    let mut cut: String = line.chars().take(max.saturating_sub(3)).collect();
    cut.push_str("...");
    cut
}

/// Base64 of the UTF-16 little-endian text, the form `-EncodedCommand` takes.
#[cfg(any(windows, test))]
fn encoded_command(script: &str) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let bytes: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let [a, b, c] = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let group = (u32::from(a) << 16) | (u32::from(b) << 8) | u32::from(c);
        for (index, shift) in [18, 12, 6, 0].into_iter().enumerate() {
            if index <= chunk.len() {
                out.push(char::from(ALPHABET[((group >> shift) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(any(windows, test))]
fn windows_args() -> Vec<String> {
    vec![
        String::from("-NoProfile"),
        String::from("-NonInteractive"),
        String::from("-EncodedCommand"),
        encoded_command(WINDOWS_SCRIPT),
    ]
}

/// `notify-send` reads the body as markup.
#[cfg(any(not(any(windows, target_os = "macos")), test))]
fn markup_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(any(not(any(windows, target_os = "macos")), test))]
fn linux_args(title: &str, body: &str) -> Vec<String> {
    [
        "--app-name=NULLRADIX",
        "--",
        title,
        markup_escape(body).as_str(),
    ]
    .map(String::from)
    .to_vec()
}

#[cfg(any(target_os = "macos", test))]
fn macos_args(title: &str, body: &str) -> Vec<String> {
    let quote = |text: &str| format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""));
    vec![
        String::from("-e"),
        format!(
            "display notification {} with title {}",
            quote(body),
            quote(title)
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOSTILE: &[&str] = &[
        "x\u{2019}+(calc)+\u{2019}",
        "\u{2018}a\u{201A}b\u{201B}",
        "`$(calc)` \"q\" 'q' $env:PATH",
        "</text><text>x</text>",
        "umlaute \u{e4}\u{f6}\u{fc} \u{1F600}",
    ];

    #[test]
    fn texts_are_one_line_and_bounded() {
        assert_eq!(clean("a\nb\tc", 10), "a b c");
        let cut = clean(&"x".repeat(BODY_MAX + 1), BODY_MAX);
        assert_eq!(cut.chars().count(), BODY_MAX);
        assert!(cut.ends_with("..."));
        let fits = clean(&"y".repeat(BODY_MAX), BODY_MAX);
        assert_eq!(fits.chars().count(), BODY_MAX);
        assert!(!fits.ends_with("..."));
    }

    fn spec() -> ToastSpec {
        ToastSpec {
            link: Some(String::from("nullradix://ticket/ARC-0042")),
            action: Some("Open ticket"),
            logo: Some(PathBuf::from(r"C:\data\toast\logo-ready.png")),
            tag: String::from("t-ARC-0042"),
            ..ToastSpec::plain("Merged", "ARC-0042 Add search", "merged into main")
        }
    }

    #[test]
    fn the_windows_script_is_fixed_ascii_without_any_text() {
        assert!(WINDOWS_SCRIPT.is_ascii());
        // the same script whatever the notice says; no text can reach the script source
        let args = windows_args();
        assert_eq!(args[2], "-EncodedCommand");
        assert_eq!(args[3], encoded_command(WINDOWS_SCRIPT));
        for var in [XML_VAR, TAG_VAR, APP_VAR] {
            assert!(WINDOWS_SCRIPT.contains(&format!("$env:{var}")), "{var}");
        }
        assert!(WINDOWS_SCRIPT.contains("$toast.Group = 'nullradix'"));
        assert!(WINDOWS_SCRIPT.contains("CreateToastNotifier($app).Show($toast)"));
        for text in HOSTILE {
            assert!(!WINDOWS_SCRIPT.contains(text));
            assert!(args.iter().all(|arg| !arg.contains(text)));
        }
        // a failing toast must end the process non-zero
        assert!(WINDOWS_SCRIPT.contains("catch {\n  exit 1\n}"));
    }

    #[test]
    fn the_xml_escapes_every_text_and_attribute() {
        let mut hostile = spec();
        hostile.title = String::from("a & <b> \"c\" 'd'");
        hostile.line1 = String::from("</text><text>x</text>");
        hostile.line2 = String::from("l'\"2");
        hostile.action = Some("Open \"x\" & <y>");
        hostile.logo = Some(PathBuf::from(r"C:\a&b\<c>.png"));
        let xml = toast_xml(&hostile);
        assert!(
            xml.contains("<text>a &amp; &lt;b&gt; &quot;c&quot; &apos;d&apos;</text>"),
            "{xml}"
        );
        assert!(xml.contains("<text>&lt;/text&gt;&lt;text&gt;x&lt;/text&gt;</text>"));
        assert!(xml.contains("<text>l&apos;&quot;2</text>"));
        assert!(xml.contains("content=\"Open &quot;x&quot; &amp; &lt;y&gt;\""));
        assert!(xml.contains(r#"src="C:\a&amp;b\&lt;c&gt;.png""#), "{xml}");
        // exactly the three texts, nothing injected
        assert_eq!(xml.matches("<text>").count(), 3);
        assert_eq!(xml.matches("<action ").count(), 1);
    }

    #[test]
    fn a_link_makes_the_toast_launch_and_adds_the_button() {
        let xml = toast_xml(&spec());
        assert!(
            xml.starts_with(
                "<toast launch=\"nullradix://ticket/ARC-0042\" activationType=\"protocol\">"
            ),
            "{xml}"
        );
        assert!(xml.contains(
            "<actions><action content=\"Open ticket\" arguments=\"nullradix://ticket/ARC-0042\" activationType=\"protocol\"/></actions>"
        ));
        assert!(xml.contains(
            "<image placement=\"appLogoOverride\" src=\"C:\\data\\toast\\logo-ready.png\"/>"
        ));
        let texts: Vec<_> = xml.match_indices("<text>").map(|(at, _)| at).collect();
        assert_eq!(texts.len(), 3);
    }

    #[test]
    fn no_link_means_no_launch_and_no_actions() {
        let mut open = spec();
        open.link = None;
        let xml = toast_xml(&open);
        assert!(!xml.contains("launch"), "{xml}");
        assert!(!xml.contains("activationType"), "{xml}");
        assert!(!xml.contains("<actions>"), "{xml}");
        // a link the checks refuse is the same as none
        for link in [
            "https://example.com/",
            "nullradix://a\"b",
            "nullradix://a b",
        ] {
            let mut refused = spec();
            refused.link = Some(link.to_owned());
            let xml = toast_xml(&refused);
            assert!(!xml.contains("launch"), "{link}: {xml}");
            assert!(!xml.contains("<actions>"), "{link}: {xml}");
            assert!(!xml.contains(link), "{link}: {xml}");
        }
        // a link without a label has no button but still launches
        let mut unlabeled = spec();
        unlabeled.action = None;
        let xml = toast_xml(&unlabeled);
        assert!(xml.contains("launch="));
        assert!(!xml.contains("<actions>"));
    }

    #[test]
    fn the_hero_image_shows_only_when_given() {
        let plain = toast_xml(&spec());
        assert!(!plain.contains("placement=\"hero\""), "{plain}");
        let mut big = spec();
        big.hero = Some(PathBuf::from(r"C:\data\toast\hero-waiting@2x.png"));
        let xml = toast_xml(&big);
        assert!(
            xml.contains(
                "<image placement=\"hero\" src=\"C:\\data\\toast\\hero-waiting@2x.png\"/>"
            )
        );
        assert!(xml.contains("appLogoOverride"));
        let mut none = spec();
        none.logo = None;
        assert!(!toast_xml(&none).contains("<image"));
    }

    #[test]
    fn an_urgent_toast_plays_the_reminder_and_the_rest_the_default() {
        let mut urgent = spec();
        urgent.urgent = true;
        assert!(
            toast_xml(&urgent)
                .ends_with("<audio src=\"ms-winsoundevent:Notification.Reminder\"/></toast>")
        );
        let calm = toast_xml(&spec());
        assert!(calm.ends_with("<audio src=\"ms-winsoundevent:Notification.Default\"/></toast>"));
        assert!(!calm.contains("Reminder"));
    }

    #[test]
    fn characters_xml_refuses_are_dropped_from_texts_and_attributes() {
        let refused =
            "a\u{0}\u{1}b\u{FFFE}c\u{FFFF}d\u{FDD0}e\u{FDEF}f\u{1FFFE}g\u{10FFFF}h\u{7F}i";
        assert_eq!(escape(refused), "abcdefghi");
        // what XML takes stays, also beyond the first plane
        assert_eq!(
            escape("\u{e4}\u{2019}\u{1F600}\u{FFFD}"),
            "\u{e4}\u{2019}\u{1F600}\u{FFFD}"
        );
        let mut hostile = spec();
        hostile.title = String::from("t\u{FFFE}x\u{FFFF}y\u{FDD0}z\u{1FFFE}");
        hostile.logo = Some(PathBuf::from(format!("C:\\x{refused}.png")));
        let xml = toast_xml(&hostile);
        for c in ['\u{FFFE}', '\u{FFFF}', '\u{FDD0}', '\u{0}', '\u{1FFFE}'] {
            assert!(!xml.contains(c), "{c:?}");
        }
        assert!(xml.contains("<text>txyz</text>"), "{xml}");
    }

    #[test]
    fn image_paths_lose_the_long_path_prefix() {
        assert_eq!(
            toast_path(Path::new(r"\\?\C:\Data\toast\logo.png")),
            r"C:\Data\toast\logo.png"
        );
        assert_eq!(
            toast_path(Path::new(r"\\?\UNC\server\share\toast")),
            r"\\server\share\toast"
        );
        assert_eq!(toast_path(Path::new(r"C:\Data\toast")), r"C:\Data\toast");
        assert_eq!(toast_path(Path::new("/a/toast")), "/a/toast");
        let mut long = spec();
        long.logo = Some(PathBuf::from(r"\\?\C:\Data\logo.png"));
        let xml = toast_xml(&long);
        assert!(xml.contains("src=\"C:\\Data\\logo.png\""), "{xml}");
        assert!(!xml.contains('?'), "{xml}");
    }

    #[test]
    fn the_texts_of_the_xml_are_one_line_and_bounded() {
        let mut long = spec();
        long.title = "t\n".repeat(TITLE_MAX);
        long.line1 = "x".repeat(LINE_MAX + 50);
        let xml = toast_xml(&long);
        assert!(!xml.contains('\n'));
        assert!(xml.contains(&format!("{}...</text>", "x".repeat(LINE_MAX - 3))));
    }

    #[test]
    fn a_tag_is_cut_to_64_characters_without_controls() {
        assert_eq!(clean_tag("t-ARC-0042"), "t-ARC-0042");
        let long = "q".repeat(100);
        assert_eq!(clean_tag(&long).chars().count(), TAG_MAX);
        assert_eq!(clean_tag("a\nb\u{0}c"), "abc");
    }

    #[test]
    fn the_plain_body_joins_both_lines() {
        let merged = ToastSpec::plain("Merged", "ARC-0001 Add search", "merged into main (abc123)");
        assert_eq!(
            plain_body(&merged),
            "ARC-0001 Add search - merged into main (abc123)"
        );
        assert_eq!(
            plain_body(&ToastSpec::plain("t", "ARC-0002", "")),
            "ARC-0002"
        );
        assert_eq!(plain_body(&ToastSpec::plain("t", "", "")), "");
    }

    #[test]
    fn an_app_id_never_holds_a_path_separator() {
        for id in [
            "NULLRADIX.Notifications",
            "NULLRADIX.Notifications.Dev",
            "a-b.c1",
        ] {
            assert!(valid_app_id(id), "{id}");
        }
        for id in ["", "a\\b", "a/b", "a b", "..\\x"] {
            assert!(!valid_app_id(id), "{id:?}");
        }
        assert!(!valid_app_id(&"a".repeat(129)));
    }

    #[test]
    fn only_short_links_of_the_app_reach_the_toast() {
        for link in ["nullradix://ticket/ARC-0042", "nullradix://open/"] {
            assert!(usable_link(link), "{link}");
        }
        for link in [
            "https://example.com/",
            "ms-settings:privacy",
            "nullradix://ticket/A B",
            "nullradix://ticket/\"x\"",
            "nullradix://open/<x>",
            "nullradix://ticket/A\n",
        ] {
            assert!(!usable_link(link), "{link}");
        }
        let long = format!("nullradix://open/{}", "a".repeat(LINK_MAX));
        assert!(!usable_link(&long));
    }

    #[test]
    fn the_command_is_utf16_base64() {
        assert_eq!(encoded_command("a"), "YQA=");
        assert_eq!(encoded_command("ab"), "YQBiAA==");
        assert_eq!(encoded_command("abc"), "YQBiAGMA");
        assert_eq!(encoded_command("\u{e4}"), "5AA=");
    }

    #[test]
    fn a_failing_helper_is_an_error_with_its_message() {
        let failed = command::Reply {
            success: false,
            stdout: String::new(),
            stderr: String::from(" boom \n"),
        };
        let error = check(&failed).unwrap_err();
        assert!(error.to_string().contains("boom"), "{error}");
        let fine = command::Reply {
            success: true,
            stdout: String::new(),
            stderr: String::new(),
        };
        assert!(check(&fine).is_ok());
    }

    #[test]
    fn the_helper_arguments_keep_texts_apart_from_options() {
        assert_eq!(
            linux_args("-t", "a <b> & c"),
            ["--app-name=NULLRADIX", "--", "-t", "a &lt;b&gt; &amp; c"]
        );
        let mac = macos_args("T \"x\"", "a\\b");
        assert_eq!(mac[0], "-e");
        assert_eq!(
            mac[1],
            "display notification \"a\\\\b\" with title \"T \\\"x\\\"\""
        );
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "shows a real toast on this desktop"]
    fn a_real_toast_with_hostile_text_shows_and_runs_no_code() {
        let marker = std::env::temp_dir().join("nullradix-toast-injection");
        let _ = std::fs::remove_file(&marker);
        let title = format!(
            "x\u{2019}+(New-Item -Path '{}' -ItemType File)+\u{2019}",
            marker.display()
        );
        show_toast(
            &ToastSpec::plain(&title, "umlaute \u{e4}\u{f6}\u{fc}", ""),
            None,
        )
        .unwrap();
        assert!(!marker.exists());
    }

    #[cfg(windows)]
    struct TestKey(String);

    #[cfg(windows)]
    impl Drop for TestKey {
        fn drop(&mut self) {
            let _ = crate::windows::registry_delete_tree(&self.0);
        }
    }

    #[cfg(windows)]
    #[test]
    fn registering_the_app_writes_its_name_and_icon_and_nothing_else() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos());
        let id = format!("NULLRADIX.Test.{}-{nanos}", std::process::id());
        let key = format!(r"Software\Classes\AppUserModelId\{id}");
        let _cleanup = TestKey(key.clone());
        let icon = Path::new(r"\\?\C:\Data\toast\logo-app.png");
        register_toast_app(&id, "NULLRADIX test", icon).unwrap();
        let read = |name| crate::windows::registry_read_string(&key, name).unwrap();
        assert_eq!(read("DisplayName").as_deref(), Some("NULLRADIX test"));
        assert_eq!(
            read("IconUri").as_deref(),
            Some(r"C:\Data\toast\logo-app.png")
        );
        assert_eq!(read("ShowInSettings"), None);
        let refused = register_toast_app(r"a\b", "x", icon).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::InvalidInput);
    }
}
