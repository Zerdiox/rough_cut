use super::commands::{self, Observation, ToLibmpv, property};
use super::coordinator::Libmpv;
use super::news::{self, News, Trouble, Unread};
use super::options::{self, Refused, StartOption};
use super::{Error, Library};
use crate::volume::Volume;
use libmpv2::Mpv;
use libmpv2::render::RenderContext;
use rc_platform::opengl::{Canvas, ContextSlintMadeCurrent, Worked};
use rc_platform::render_context;
#[cfg(any(test, feature = "test-support"))]
use rc_platform::screenshot::{self, Screenshot};
use std::time::{Duration, Instant};

const LONGEST_WAIT_FOR_LIBMPV_TO_SHUT_DOWN: Duration = Duration::from_secs(2);
const TOLD_WITHOUT_A_NUMBER_OF_OUR_OWN: u64 = 0;

pub struct Player {
    kept_for_the_whole_program: &'static Mpv,
}

#[derive(Clone, Copy)]
pub struct Controls(&'static Mpv);

#[derive(Clone, Copy)]
pub struct Renders(&'static Mpv);

impl Player {
    pub fn start(library: &Library, volume: Volume) -> Result<Self, Error> {
        Self::start_with(library, &options::at_start(volume))
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn start_without_a_window(library: &Library, volume: Volume) -> Result<Self, Error> {
        Self::start_with(library, &options::at_start_without_a_window(volume))
    }

    fn start_with(library: &Library, options: &[StartOption]) -> Result<Self, Error> {
        library.load()?;
        let mut refused = None;
        let started = Mpv::with_initializer(|libmpv| {
            options::set_all(options, |name, value| libmpv.set_option(name, value)).map_err(
                |(option, why)| {
                    refused = Some(option);
                    why
                },
            )
        });
        match (started, refused) {
            (Ok(libmpv), _) => Ok(Self {
                kept_for_the_whole_program: Box::leak(Box::new(libmpv)),
            }),
            (Err(why), Some(Refused { option, value })) => {
                Err(Error::OptionRefused { option, value, why })
            }
            (Err(unstarted), None) => Err(Error::NotStarted(unstarted)),
        }
    }

    pub fn controls_for_the_coordinator(&self) -> Controls {
        Controls(self.kept_for_the_whole_program)
    }

    pub fn renders_for_the_window(&self) -> Renders {
        Renders(self.kept_for_the_whole_program)
    }

    fn quit_and_wait_until_libmpv_has_shut_down(&self) {
        let controls = self.controls_for_the_coordinator();
        if let Err(untold) = controls.send(&commands::to_quit()) {
            eprintln!(
                "libmpv could not be told to quit: {}",
                super::meaning(&untold)
            );
            return;
        }
        let waited_until = Instant::now() + LONGEST_WAIT_FOR_LIBMPV_TO_SHUT_DOWN;
        loop {
            let left = waited_until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                eprintln!(
                    "libmpv did not say within {} s that it has shut down",
                    LONGEST_WAIT_FOR_LIBMPV_TO_SHUT_DOWN.as_secs()
                );
                return;
            }
            match controls.news_within(left) {
                Ok(_news_of_a_player_that_is_quitting) => {}
                Err(Trouble::ShutDown) => return,
                Err(Trouble::Reported(while_quitting)) => eprintln!(
                    "libmpv reported while it quit: {}",
                    super::meaning(&while_quitting)
                ),
            }
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.quit_and_wait_until_libmpv_has_shut_down();
    }
}

impl Libmpv for Controls {
    fn send(&self, instruction: &ToLibmpv) -> libmpv2::Result<()> {
        match instruction {
            ToLibmpv::Pause(paused) => self.0.set_property(property::PAUSE, news::said(*paused)),
            ToLibmpv::Command { name, arguments } => {
                let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
                self.0.command(name, &arguments)
            }
            ToLibmpv::Observe(Observation { property, told_as }) => {
                self.0
                    .observe_property(property, *told_as, TOLD_WITHOUT_A_NUMBER_OF_OUR_OWN)
            }
            ToLibmpv::NumberTheNewestSeek(number) => {
                self.0.set_property(property::NEWEST_SEEK, *number)
            }
        }
    }

    fn news_within(&self, wait: Duration) -> Result<Option<News>, Trouble> {
        news::told_by(self.0.wait_event(wait.as_secs_f64()))
    }

    fn is_seeking(&self) -> Result<bool, Unread> {
        let said: String = self
            .0
            .get_property(property::SEEKING)
            .map_err(Unread::Refused)?;
        news::yes_or_no(&said).ok_or(Unread::NeitherYesNorNo(said))
    }

    fn position(&self) -> Result<Duration, Unread> {
        let seconds: f64 = self
            .0
            .get_property(property::POSITION)
            .map_err(Unread::Refused)?;
        news::time_of(seconds).ok_or(Unread::NoTime(seconds))
    }

    fn volume(&self) -> Result<f64, Unread> {
        self.0
            .get_property(property::VOLUME)
            .map_err(Unread::Refused)
    }
}

#[cfg(any(test, feature = "test-support"))]
impl Controls {
    pub fn screenshot(self) -> Result<Screenshot, screenshot::Error> {
        screenshot::of_the_picture_shown_now(self.0)
    }

    pub fn another_listener(self) -> libmpv2::Result<Mpv> {
        self.0.create_client(None)
    }
}

impl Renders {
    pub fn context_made_while_slints_context_is_current(
        self,
        canvas: &Canvas,
        current: &ContextSlintMadeCurrent<'_>,
    ) -> Worked<libmpv2::Result<RenderContext<'static>>> {
        render_context::made_while_slints_context_is_current(self.0, canvas, current)
    }
}
