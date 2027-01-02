use rc_player::clips::Marks;
use rc_player::recordings::Playable;
use rc_player::timing::Timeline;
use rc_tools::ffmpeg::Tools;
use rc_tools::probe::{self, Recording, probe};
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug)]
pub struct Source {
    recording: PathBuf,
    facts: Recording,
}

impl Source {
    pub fn open(tools: &Tools, recording: PathBuf) -> Result<Self, probe::Error> {
        let facts = probe(tools, &recording)?;
        Ok(Self { recording, facts })
    }

    pub fn frame_rate_is_constant(&self) -> bool {
        self.facts.frame_rate_is_constant
    }

    pub fn length(&self) -> Duration {
        self.facts.length
    }

    pub fn time_between_frames(&self) -> Duration {
        self.facts.frame_rate.time_of_frame(1)
    }
}

impl Playable for Source {
    fn file(&self) -> &Path {
        &self.recording
    }

    fn timeline(&self) -> Timeline {
        Timeline {
            frame_rate: self.facts.frame_rate,
            last_frame: self.facts.frame_count.saturating_sub(1),
        }
    }

    fn marks_when_opened(&self) -> Marks {
        Marks::default()
    }
}
