//! The About page: the version, the commit, the license, a link to the project on GitHub and
//! the changelog.

use gpui::{IntoElement, ParentElement, Styled, div, px};
use gpui_component::button::Button;
use gpui_component::text::TextView;

use crate::ui::{self, GRAY, LIGHT_GRAY, WHITE, heading, text};

const PROJECT_URL: &str = env!("CARGO_PKG_REPOSITORY");

/// The commit of the build. The justfile sets it, so a build with only `cargo` has none.
const COMMIT: Option<&str> = option_env!("CHECKING_COMMIT");

/// This path is a symbolic link to the file of the workspace, because a published crate can only
/// contain files of its own directory.
const CHANGELOG: &str = include_str!("../../CHANGELOG.md");

pub fn render() -> impl IntoElement {
    ui::section(
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(8.0))
            .child(heading("checking", 24.0, WHITE))
            .child(text(version_line(COMMIT), 14.0, GRAY))
            .child(text(
                "An iRacing telemetry app and overlay, with tools for the Dallara IR18 on ovals.",
                14.0,
                LIGHT_GRAY,
            ))
            .child(text(
                "Get new versions, read the instructions and report problems on GitHub:",
                14.0,
                LIGHT_GRAY,
            ))
            .child(text(PROJECT_URL, 14.0, WHITE))
            .child(
                Button::new("open-project")
                    .label("Open GitHub page")
                    .on_click(|_, _, cx| cx.open_url(PROJECT_URL)),
            )
            .child(text(
                concat!("License: ", env!("CARGO_PKG_LICENSE")),
                14.0,
                GRAY,
            ))
            .child(heading("Changelog", 18.0, WHITE))
            .child(TextView::markdown("changelog", release_notes(CHANGELOG)).w_full()),
    )
}

/// The changelog from its first release, without the title and the text about the format.
fn release_notes(changelog: &str) -> &str {
    changelog
        .find("\n## ")
        .map_or(changelog, |newline| &changelog[newline + 1..])
}

/// The version, and the commit if it is known. Outside a git repository, the justfile sets an empty
/// commit.
fn version_line(commit: Option<&str>) -> String {
    let version = env!("CARGO_PKG_VERSION");
    match commit {
        None | Some("") => format!("Version {version}"),
        Some(commit) => format!("Version {version} ({commit})"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VERSION: &str = env!("CARGO_PKG_VERSION");

    #[test]
    fn version_line_shows_the_commit() {
        assert_eq!(
            version_line(Some("b17b8fb-dirty")),
            format!("Version {VERSION} (b17b8fb-dirty)")
        );
    }

    #[test]
    fn version_line_without_a_commit_shows_only_the_version() {
        for commit in [None, Some("")] {
            assert_eq!(version_line(commit), format!("Version {VERSION}"));
        }
    }

    #[test]
    fn release_notes_start_at_the_first_release() {
        for (changelog, notes) in [
            (
                "# Changelog\n\nFormat.\n\n## [0.2.0]\n\n### Added\n\n## [0.1.0]\n",
                "## [0.2.0]\n\n### Added\n\n## [0.1.0]\n",
            ),
            ("# Changelog\n", "# Changelog\n"),
            ("", ""),
        ] {
            assert_eq!(release_notes(changelog), notes);
        }
    }
}
