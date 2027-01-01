use crate::volume::Volume;
use libmpv2::mpv_error;

const FULL_VOLUME_OF_LIBMPV: f32 = 100.0;
const YES: &str = "yes";
const NO: &str = "no";
const VIDEO_OUTPUT: &str = "vo";
#[cfg(any(test, feature = "test-support"))]
const SOUND_OUTPUT: &str = "ao";
#[cfg(any(test, feature = "test-support"))]
const NO_OUTPUT: &str = "null";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Needed {
    Always,
    WhenTheBuildHasIt,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartOption {
    pub name: &'static str,
    pub value: String,
    pub needed: Needed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub option: &'static str,
    pub value: String,
}

pub fn at_start(volume: Volume) -> Vec<StartOption> {
    let always = |name, value: &str| StartOption {
        name,
        value: value.to_owned(),
        needed: Needed::Always,
    };
    vec![
        always("config", NO),
        always("load-scripts", NO),
        always("ytdl", NO),
        StartOption {
            needed: Needed::WhenTheBuildHasIt,
            ..always("osc", NO)
        },
        always("terminal", NO),
        always("input-default-bindings", NO),
        always("input-vo-keyboard", NO),
        always("osd-level", "0"),
        always(VIDEO_OUTPUT, "libmpv"),
        always("hwdec", NO),
        always("video-timing-offset", "0"),
        always("audio-display", NO),
        always("sub-auto", NO),
        always("idle", YES),
        always("keep-open", YES),
        always("pause", YES),
        always(
            "volume",
            &volume.applied_to(FULL_VOLUME_OF_LIBMPV).to_string(),
        ),
    ]
}

#[cfg(any(test, feature = "test-support"))]
pub fn at_start_without_a_window(volume: Volume) -> Vec<StartOption> {
    let to_nowhere = |name| StartOption {
        name,
        value: NO_OUTPUT.to_owned(),
        needed: Needed::Always,
    };
    at_start(volume)
        .into_iter()
        .map(|option| {
            if option.name == VIDEO_OUTPUT {
                to_nowhere(VIDEO_OUTPUT)
            } else {
                option
            }
        })
        .chain([to_nowhere(SOUND_OUTPUT)])
        .collect()
}

pub fn set_all(
    options: &[StartOption],
    mut set: impl FnMut(&str, &str) -> libmpv2::Result<()>,
) -> Result<(), (Refused, libmpv2::Error)> {
    for option in options {
        match set(option.name, &option.value) {
            Ok(()) => {}
            Err(libmpv2::Error::Raw(mpv_error::OptionNotFound))
                if option.needed == Needed::WhenTheBuildHasIt => {}
            Err(why) => {
                let refused = Refused {
                    option: option.name,
                    value: option.value.clone(),
                };
                return Err((refused, why));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Needed, Refused, StartOption, at_start, at_start_without_a_window, set_all};
    use crate::volume::Volume;
    use libmpv2::mpv_error;

    fn names_and_values(options: &[StartOption]) -> Vec<(&str, &str)> {
        options
            .iter()
            .map(|option| (option.name, option.value.as_str()))
            .collect()
    }

    fn volume_asked_of_libmpv(level: f32) -> String {
        at_start(Volume::new(level).unwrap())
            .into_iter()
            .find(|option| option.name == "volume")
            .unwrap()
            .value
    }

    fn the_build_lacks(missing: &'static str) -> impl FnMut(&str, &str) -> libmpv2::Result<()> {
        move |name, _value| {
            if name == missing {
                Err(libmpv2::Error::Raw(mpv_error::OptionNotFound))
            } else {
                Ok(())
            }
        }
    }

    #[test]
    fn libmpv_is_started_silent_towards_the_user_paused_and_drawing_only_where_it_is_told() {
        assert_eq!(
            names_and_values(&at_start(Volume::FULL)),
            [
                ("config", "no"),
                ("load-scripts", "no"),
                ("ytdl", "no"),
                ("osc", "no"),
                ("terminal", "no"),
                ("input-default-bindings", "no"),
                ("input-vo-keyboard", "no"),
                ("osd-level", "0"),
                ("vo", "libmpv"),
                ("hwdec", "no"),
                ("video-timing-offset", "0"),
                ("audio-display", "no"),
                ("sub-auto", "no"),
                ("idle", "yes"),
                ("keep-open", "yes"),
                ("pause", "yes"),
                ("volume", "100"),
            ]
        );
    }

    #[test]
    fn without_a_window_libmpv_is_started_the_same_but_for_where_picture_and_sound_go() {
        let for_the_window = at_start(Volume::SILENT);
        let without_a_window = at_start_without_a_window(Volume::SILENT);

        let (as_for_the_window, added) = without_a_window.split_at(for_the_window.len());
        let differing: Vec<(&StartOption, &StartOption)> = for_the_window
            .iter()
            .zip(as_for_the_window)
            .filter(|(for_the_window, without_a_window)| for_the_window != without_a_window)
            .collect();
        let picture_to_nowhere = StartOption {
            name: "vo",
            value: "null".to_owned(),
            needed: Needed::Always,
        };
        let sound_to_nowhere = StartOption {
            name: "ao",
            value: "null".to_owned(),
            needed: Needed::Always,
        };
        assert_eq!(differing.len(), 1, "{differing:?}");
        assert_eq!(differing[0].0.name, "vo");
        assert_eq!(differing[0].1, &picture_to_nowhere);
        assert_eq!(added, [sound_to_nowhere]);
    }

    #[test]
    fn the_volume_given_from_nothing_to_one_is_asked_of_libmpv_from_nothing_to_a_hundred() {
        assert_eq!(volume_asked_of_libmpv(0.0), "0");
        assert_eq!(volume_asked_of_libmpv(0.25), "25");
        assert_eq!(volume_asked_of_libmpv(0.5), "50");
        assert_eq!(volume_asked_of_libmpv(1.0), "100");
    }

    #[test]
    fn only_the_on_screen_controller_may_be_missing_from_the_build() {
        let may_be_missing: Vec<&str> = at_start(Volume::FULL)
            .into_iter()
            .filter(|option| option.needed == Needed::WhenTheBuildHasIt)
            .map(|option| option.name)
            .collect();

        assert_eq!(may_be_missing, ["osc"]);
    }

    #[test]
    fn every_option_is_set_in_the_order_given() {
        let options = at_start(Volume::SILENT);
        let mut set = Vec::new();

        let done = set_all(&options, |name, value| {
            set.push((name.to_owned(), value.to_owned()));
            Ok(())
        });

        assert_eq!(done, Ok(()));
        let set: Vec<(&str, &str)> = set
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect();
        assert_eq!(set, names_and_values(&options));
        assert_eq!(set.len(), 17);
    }

    #[test]
    fn a_build_without_the_on_screen_controller_starts_all_the_same() {
        let options = at_start(Volume::SILENT);
        let mut lacks_it = the_build_lacks("osc");
        let mut asked = Vec::new();

        let done = set_all(&options, |name, value| {
            asked.push(name.to_owned());
            lacks_it(name, value)
        });

        assert_eq!(done, Ok(()));
        assert_eq!(asked.len(), options.len());
    }

    #[test]
    fn a_build_without_any_other_option_is_refused_by_the_name_of_that_option() {
        let options = at_start(Volume::SILENT);
        let mut asked = Vec::new();
        let mut lacks_it = the_build_lacks("ytdl");

        let done = set_all(&options, |name, value| {
            asked.push(name.to_owned());
            lacks_it(name, value)
        });

        assert_eq!(
            done,
            Err((
                Refused {
                    option: "ytdl",
                    value: "no".to_owned(),
                },
                libmpv2::Error::Raw(mpv_error::OptionNotFound)
            ))
        );
        assert_eq!(asked, ["config", "load-scripts", "ytdl"]);
    }

    #[test]
    fn an_on_screen_controller_refused_for_another_reason_stops_the_start() {
        let options = at_start(Volume::SILENT);

        let done = set_all(&options, |name, _value| {
            if name == "osc" {
                Err(libmpv2::Error::Raw(mpv_error::OptionFormat))
            } else {
                Ok(())
            }
        });

        assert_eq!(
            done,
            Err((
                Refused {
                    option: "osc",
                    value: "no".to_owned(),
                },
                libmpv2::Error::Raw(mpv_error::OptionFormat)
            ))
        );
    }
}
