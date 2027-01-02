# Spec Delta

## ADDED Requirements

### Requirement: The file chosen last is the one that opens
When the user chooses files shortly after one another, the recording that ends up open SHALL be the
last one chosen that RoughCut can play, whichever file it finishes checking first. The message that
a file could not be opened SHALL name the last such file chosen, and SHALL stay until a file chosen
after it opens.

#### Scenario: Two recordings chosen shortly after one another
- **WHEN** the user chooses a recording and, before it is shown, chooses a second recording
- **THEN** the second recording is the one that ends up open, also when the first took longer to
  check

#### Scenario: A file that is not a recording chosen while a recording still loads
- **WHEN** the user chooses a recording and, before it is shown, chooses a file that is not a
  recording
- **THEN** the recording opens, and the message that names the second file is still shown

#### Scenario: A recording chosen after a file that is not a recording
- **WHEN** the user chooses a file that is not a recording and then chooses a recording
- **THEN** the recording opens and no message about the first file is shown, also when the first
  file took longer to check

### Requirement: Nothing of a recording stays once none is open
When a recording was open and none is open any more, the window SHALL look as it did before any
recording was opened, apart from the message: the time SHALL read 00:00:00.000, the timeline SHALL
hold no length, playhead position, markers or clips of the earlier recording, and the control SHALL
show Play.

#### Scenario: A recording that fails while it plays
- **WHEN** a recording that is playing can no longer be played and nothing is open after it
- **THEN** a message names it, the window says how to open a recording, the time reads
  00:00:00.000, the control shows Play and the timeline shows nothing of that recording

### Requirement: A recording opens even when RoughCut missed word from its player
When RoughCut was too busy to follow everything its player told it while a recording loaded, the
recording SHALL still be shown, paused on its first frame, once the player has it ready. The window
SHALL NOT keep waiting for a recording that is ready.

#### Scenario: A busy PC while a recording loads
- **WHEN** the user opens a recording while the PC is so busy that RoughCut misses part of what
  its player tells it
- **THEN** the recording's first frame is shown paused, the time reads 00:00:00.000 and the
  playback controls can be used
