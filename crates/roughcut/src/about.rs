use rc_tools::bundle::Tool;

const ROUGHCUT_SOURCE: &str = "https://github.com/Zerdiox/rough_cut";

pub fn lines(tools: &[Tool], notices: &str) -> Vec<String> {
    let mut lines = vec![
        "RoughCut is free software under the GNU General Public License version 3.".to_owned(),
        format!("Its source is at {ROUGHCUT_SOURCE}."),
        String::new(),
        "Built-in video tools".to_owned(),
    ];
    for tool in tools {
        lines.extend([
            String::new(),
            format!("{} {}", tool.tool, tool.version),
            format!("  Built by: {}", tool.built_by),
            format!("  Licence: {}", tool.licence),
            format!("  Source: {}", tool.source),
        ]);
    }
    lines.push(String::new());
    if notices.is_empty() {
        lines.push(
            "The full licence texts are part of RoughCut's released versions; in the source \
             they are written by `cargo xtask notices`."
                .to_owned(),
        );
    } else {
        lines.extend(notices.lines().map(str::to_owned));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::lines;
    use rc_tools::bundle::Tool;

    fn tool(name: &str, version: &str, licence: &str, source: &str) -> Tool {
        Tool {
            tool: name.to_owned(),
            version: version.to_owned(),
            licence: licence.to_owned(),
            built_by: format!("the builder of {name}"),
            source: source.to_owned(),
        }
    }

    fn the_two_tools() -> Vec<Tool> {
        vec![
            tool(
                "FFmpeg",
                "9.0.2",
                "GPL-3.0-or-later",
                "https://example.invalid/ffmpeg-source",
            ),
            tool(
                "libmpv",
                "mpv v0.42.0-269-gafd386480",
                "GPL-2.0-or-later",
                "https://example.invalid/mpv-source",
            ),
        ]
    }

    #[test]
    fn about_names_each_built_in_tool_with_its_version_its_licence_and_where_its_source_is() {
        let about = lines(&the_two_tools(), "").join("\n");

        for needed in [
            "FFmpeg 9.0.2",
            "Licence: GPL-3.0-or-later",
            "Source: https://example.invalid/ffmpeg-source",
            "libmpv mpv v0.42.0-269-gafd386480",
            "Licence: GPL-2.0-or-later",
            "Source: https://example.invalid/mpv-source",
            "the builder of libmpv",
        ] {
            assert!(about.contains(needed), "{needed} is missing from:\n{about}");
        }
    }

    #[test]
    fn about_says_that_roughcut_is_free_software_and_where_its_own_source_is() {
        let about = lines(&the_two_tools(), "").join("\n");

        assert!(
            about.contains("GNU General Public License version 3"),
            "{about}"
        );
        assert!(
            about.contains("https://github.com/Zerdiox/rough_cut"),
            "{about}"
        );
    }

    #[test]
    fn the_notices_follow_line_by_line_exactly_as_they_were_written() {
        let notices = "RoughCut 0.1.0\n==============\n\nThe licence of RoughCut\n  indented\n";

        let about = lines(&the_two_tools(), notices);

        let written: Vec<&str> = notices.lines().collect();
        assert_eq!(
            about.get(about.len() - written.len()..),
            Some(
                written
                    .iter()
                    .map(|line| (*line).to_owned())
                    .collect::<Vec<_>>()
                    .as_slice()
            )
        );
    }

    #[test]
    fn a_build_without_the_notices_says_where_they_come_from() {
        let about = lines(&the_two_tools(), "").join("\n");

        assert!(
            about.contains("The full licence texts are part of RoughCut's released versions"),
            "{about}"
        );
    }
}
