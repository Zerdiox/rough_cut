use super::commands::{self, Observation, ToLibmpv, property};
use super::coordinator::Libmpv;
use super::listener::Unheard;
use super::news::{self, Unread};
use super::options::{self, Refused, StartOption};
use super::{Error, Library};
use crate::volume::Volume;
#[cfg(feature = "test-support")]
use rc_platform::mpv::Events;
use rc_platform::mpv::{self, Commands, NotStarted, PlaylistEntry, RenderContext, Starting, code};
use rc_platform::opengl::{Canvas, ContextSlintMadeCurrent, Worked};
#[cfg(feature = "test-support")]
use rc_platform::screenshot::{self, Screenshot};
use std::time::Duration;

pub struct Player {
    told_to_quit_when_dropped: Commands,
}

#[derive(Clone)]
pub struct Controls {
    commands: Commands,
}

#[derive(Clone)]
pub struct Renders(Commands);

impl Player {
    pub fn start(library: &Library, volume: Volume) -> Result<(Self, Controls, Unheard), Error> {
        Self::start_with(library, &options::at_start(volume))
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn start_without_a_window(
        library: &Library,
        volume: Volume,
    ) -> Result<(Self, Controls, Unheard), Error> {
        Self::start_with(library, &options::at_start_without_a_window(volume))
    }

    fn start_with(
        library: &Library,
        options: &[StartOption],
    ) -> Result<(Self, Controls, Unheard), Error> {
        let loaded = library.load()?;
        let mut starting = Starting::new(&loaded).map_err(Error::NotStarted)?;
        options::set_all(options, |name, value| starting.set_option(name, value)).map_err(
            |(Refused { option, value }, why)| Error::OptionRefused { option, value, why },
        )?;
        let (commands, events) = starting.started().map_err(|unstarted| match unstarted {
            NotStarted::Refused(why) => Error::NotStarted(why),
            NotStarted::AnotherBuild { found } => Error::AnotherBuild { found },
        })?;
        let player = Self {
            told_to_quit_when_dropped: commands.clone(),
        };
        let unheard = Unheard::of(events, commands.clone());
        Ok((player, Controls { commands }, unheard))
    }

    pub fn renders_for_the_window(&self) -> Renders {
        Renders(self.told_to_quit_when_dropped.clone())
    }

    #[cfg(feature = "test-support")]
    pub fn looks_for_tests(&self) -> Looks {
        Looks(self.told_to_quit_when_dropped.clone())
    }
}

#[cfg(feature = "test-support")]
#[derive(Clone)]
pub struct Looks(Commands);

#[cfg(feature = "test-support")]
impl Looks {
    pub fn screenshot(&self) -> Result<Screenshot, screenshot::Error> {
        screenshot::of_the_picture_shown_now(&self.0)
    }

    pub fn another_listener(&self) -> Result<(Commands, Events), mpv::Error> {
        self.0.another_client()
    }

    pub fn is_seeking(&self) -> Result<bool, Unread> {
        is_seeking(&self.0)
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        if let Err(untold) = sent(&self.told_to_quit_when_dropped, &commands::to_quit()) {
            eprintln!(
                "libmpv could not be told to quit: {}",
                super::meaning(&untold)
            );
        }
    }
}

fn sent(commands: &Commands, instruction: &ToLibmpv) -> Result<(), mpv::Error> {
    match instruction {
        ToLibmpv::Pause(paused) => commands.set_text(property::PAUSE, news::said(*paused)),
        ToLibmpv::Command { name, arguments } => {
            let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
            commands.command(name, &arguments)
        }
        ToLibmpv::Observe(Observation { property, told_as }) => {
            commands.observe(property, *told_as)
        }
        ToLibmpv::NumberTheNewestSeek(number) => {
            commands.set_whole_number(property::NEWEST_SEEK, *number)
        }
    }
}

fn is_seeking(commands: &Commands) -> Result<bool, Unread> {
    let said = commands
        .text_of(property::SEEKING)
        .map_err(Unread::Refused)?;
    news::yes_or_no(&said).ok_or(Unread::NeitherYesNorNo(said))
}

impl Libmpv for Controls {
    fn send(&self, instruction: &ToLibmpv) -> Result<(), mpv::Error> {
        sent(&self.commands, instruction)
    }

    fn is_seeking(&self) -> Result<bool, Unread> {
        is_seeking(&self.commands)
    }

    fn position(&self) -> Result<Duration, Unread> {
        let seconds = self
            .commands
            .number_of(property::POSITION)
            .map_err(Unread::Refused)?;
        news::time_of(seconds).ok_or(Unread::NoTime(seconds))
    }

    fn entry_it_was_told_to_load(&self) -> Result<PlaylistEntry, Unread> {
        self.commands
            .whole_number_of(property::ENTRY_JUST_LOADED)
            .map(PlaylistEntry)
            .map_err(Unread::Refused)
    }

    fn has_a_picture(&self) -> Result<bool, Unread> {
        match self
            .commands
            .whole_number_of(property::WIDTH_OF_THE_DECODED_PICTURE)
        {
            Ok(_width) => Ok(true),
            Err(mpv::Error::Code(code::PROPERTY_UNAVAILABLE)) => Ok(false),
            Err(refused) => Err(Unread::Refused(refused)),
        }
    }
}

impl Renders {
    pub fn context_made_while_slints_context_is_current(
        &self,
        canvas: &Canvas,
        current: &ContextSlintMadeCurrent<'_>,
    ) -> Worked<Result<RenderContext, mpv::Error>> {
        RenderContext::made_while_slints_context_is_current(&self.0, canvas, current)
    }
}
