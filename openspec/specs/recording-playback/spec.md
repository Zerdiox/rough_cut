# recording-playback Specification

## Purpose

Defines how a user opens a recording in RoughCut and watches it: playing and pausing, moving to any
moment on the timeline, and stepping through single frames to find the exact one.

## Requirements

### Requirement: A recording is opened from the window or at start
The user SHALL be able to open a recording with an Open control that shows Windows' file chooser,
and by starting RoughCut with a recording. Until a recording is open, the window SHALL say how to
open one. Once opened, the first frame SHALL be shown, paused, with the time at 00:00:00.000 and the
timeline spanning the recording's whole length. Opening another recording SHALL replace the one
that is open.

#### Scenario: Opening from the window
- **WHEN** the user chooses a recording in the file chooser
- **THEN** its first frame is shown paused, the time reads 00:00:00.000 and the timeline spans its
  length

#### Scenario: Nothing open yet
- **WHEN** RoughCut is started without a recording
- **THEN** the window says how to open one and the playback controls cannot be used

#### Scenario: While a recording loads
- **WHEN** a recording has been chosen and its first frame is not shown yet
- **THEN** the playback controls cannot be used until it is

#### Scenario: A file that is not a recording
- **WHEN** the user chooses a file RoughCut cannot play
- **THEN** a message names the file and says it could not be opened, and the window stays usable
  with whatever was open before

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

#### Scenario: A recording whose sound plays but whose picture cannot be shown
- **WHEN** the user chooses a recording of which RoughCut can play the sound but cannot show the
  picture
- **THEN** it is not played with its sound alone: a message names the file and says it could not
  be opened, and the recording that was open is shown again, paused on the frame where it stood;
  with nothing open before, the window says how to open a recording

#### Scenario: A file chosen while another was still loading
- **WHEN** the user chooses a second file before the first one chosen has shown its first frame,
  and the second has video in it but RoughCut turns out not to be able to play it
- **THEN** a message names the second file, and the recording that was last shown is shown again,
  paused on the frame where it stood; with none shown before, the window says how to open a
  recording

#### Scenario: The recording that was open will not open again either
- **WHEN** the user chooses a file that will not play, and the recording that was open cannot be
  shown again either
- **THEN** the message names the file the user chose, and the window says how to open a recording

#### Scenario: A recording that stops playing after it was shown
- **WHEN** a recording that was opened and shown can later no longer be played
- **THEN** a message names it and says it could not be opened, and the window says how to open a
  recording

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

### Requirement: Play and Pause
The user SHALL be able to play the recording, with picture and sound together at the recording's own
speed, and to pause it. Pausing SHALL stop picture and sound at once. The control SHALL show what
pressing it will do next.

#### Scenario: Playing
- **WHEN** the user presses Play
- **THEN** picture and sound play together, the time and the playhead advance in real time, and the
  control shows Pause

#### Scenario: Pausing
- **WHEN** the user presses Pause while playing
- **THEN** picture and sound stop, the time stands still, and the control shows Play

### Requirement: Sound stays with the picture
Sound and picture SHALL stay together while playing, also after the user has moved to another
moment.

#### Scenario: After moving while playing
- **WHEN** the user clicks another place on the timeline while the recording plays
- **THEN** playing continues from there with the sound matching the picture

### Requirement: A recording plays at its own frame rate
RoughCut SHALL show every frame of a recording while it plays, at the recording's own rate, on a PC
able to play it. A recording at 60 frames a second SHALL NOT be shown at a lower rate.

#### Scenario: A recording at 60 frames a second
- **WHEN** a 1080p recording at 60 frames a second plays
- **THEN** 60 different pictures are shown each second, with under 1 in 100 skipped

### Requirement: Clicking the timeline goes to that moment
Clicking a place on the timeline SHALL show the frame nearest to that moment and move the playhead
there. If the recording was playing it SHALL keep playing from there; if it was paused it SHALL stay
paused.

#### Scenario: Clicking while paused
- **WHEN** the user clicks the middle of the timeline while paused
- **THEN** the frame nearest the middle of the recording is shown and the recording stays paused

### Requirement: Dragging along the timeline scrubs
While the user drags along the timeline, the playhead SHALL stay under the pointer and the picture
SHALL keep following it with pictures from close to the pointer's moment. When the user lets go, the
frame nearest the moment let go SHALL be shown.

#### Scenario: Dragging
- **WHEN** the user drags the pointer along the timeline
- **THEN** the playhead stays under the pointer and new pictures keep appearing as it moves

#### Scenario: Letting go
- **WHEN** the user lets go of the timeline
- **THEN** the picture shown is the frame nearest the moment under the pointer, not a nearby one
  left over from the drag

#### Scenario: Letting go elsewhere
- **WHEN** the user presses somewhere else in the window, moves onto the timeline and lets go there
- **THEN** the recording stays where it was

### Requirement: Stepping moves exactly one frame
Step forward and Step back SHALL pause the recording and show the next or the previous frame,
exactly one frame away. At the first frame Step back SHALL stay there; at the last frame Step
forward SHALL stay there.

#### Scenario: Stepping forward and back
- **WHEN** the user presses Step forward and then Step back
- **THEN** the next frame is shown, then the frame that was shown before

#### Scenario: Stepping right after letting go
- **WHEN** the user lets go of the timeline and presses Step back at once
- **THEN** the frame before the one let go on is shown

#### Scenario: At the last frame
- **WHEN** the last frame is shown and the user presses Step forward
- **THEN** the last frame stays shown

### Requirement: The time shown is the time of the frame on screen
The time display SHALL show the time of the frame that is on screen, as hours, minutes, seconds and
milliseconds. The picture and the time SHALL never show different moments once a move has settled.

#### Scenario: After a step
- **WHEN** the user steps one frame forward in a recording at 30 frames a second
- **THEN** the time advances by one frame's length, about 33 milliseconds, and the picture is that
  frame

#### Scenario: After the window was busy
- **WHEN** the user steps while the window is slow to redraw
- **THEN** the picture still catches up with the time shown

### Requirement: The end of the recording
Reaching the end while playing SHALL pause on the last frame with the control showing Play. Pressing
Play there SHALL start again from the beginning.

#### Scenario: Playing to the end
- **WHEN** the recording plays to its end
- **THEN** the last frame stays shown, paused

#### Scenario: Play at the end
- **WHEN** the user presses Play while the last frame is shown
- **THEN** the recording plays from its beginning

### Requirement: A recording without sound plays
A recording that has no sound SHALL open and play like any other, in silence, and closing it SHALL
NOT be reported as a failure.

#### Scenario: Video only
- **WHEN** the user opens and plays a recording without sound and closes RoughCut
- **THEN** the picture plays, and RoughCut closes without an error message

### Requirement: The picture fits the window
The picture SHALL be scaled to fit the space the window gives it, keeping its shape, and SHALL
follow when the window is resized.

#### Scenario: Resizing
- **WHEN** the user makes the window larger
- **THEN** the picture grows with it and is neither stretched nor cut off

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
