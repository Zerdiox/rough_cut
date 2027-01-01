# Spec Delta

## ADDED Requirements

### Requirement: A file that will not play leaves what was open
A file that RoughCut turns out not to be able to play SHALL never cost the user the recording that
is open. A message SHALL name the file and say it could not be opened, and the recording that was
open SHALL be shown again, paused on the frame where it stood. With nothing open before, the window
SHALL say how to open a recording.

#### Scenario: A file that looks like a recording but will not play
- **WHEN** a recording is open and the user chooses a file that has video in it but that RoughCut
  turns out not to be able to play
- **THEN** a message names the file and says it could not be opened, and the recording that was
  open is shown again, paused on the frame where it stood, with its own time and timeline

#### Scenario: A file that will not play with nothing open before
- **WHEN** no recording is open and the user chooses a file that has video in it but that RoughCut
  turns out not to be able to play
- **THEN** a message names the file and says it could not be opened, and the window says how to
  open a recording

### Requirement: Another recording starts clean
Opening another recording SHALL show that recording's first frame, paused, with the time at
00:00:00.000, whatever the recording before it was doing. Neither the picture, the time nor the
sound of the earlier recording SHALL be shown or heard for the new one.

#### Scenario: Opening another while the first plays
- **WHEN** the user opens another recording while the one that is open is playing
- **THEN** the new recording's first frame is shown paused, the time reads 00:00:00.000, the
  control shows Play and no sound plays

#### Scenario: Opening another while the first is moving
- **WHEN** the user opens another recording right after clicking or dragging on the timeline of
  the one that is open
- **THEN** the new recording's first frame is shown paused with the time at 00:00:00.000, and
  neither the time nor the picture of the earlier recording is shown for the new one

## MODIFIED Requirements

### Requirement: Closing leaves nothing running
Closing the window SHALL stop picture and sound and end RoughCut completely, whatever it was doing.
The window SHALL go away at once, and RoughCut SHALL have ended within 5 seconds of the close even
when its player does not answer.

#### Scenario: Closing while playing
- **WHEN** the user closes the window while the recording plays
- **THEN** the sound stops and no part of RoughCut keeps running

#### Scenario: Closing when the player does not answer
- **WHEN** the user closes the window while the player is stuck and answers nothing
- **THEN** the window goes away at once and no part of RoughCut is running 5 seconds later
