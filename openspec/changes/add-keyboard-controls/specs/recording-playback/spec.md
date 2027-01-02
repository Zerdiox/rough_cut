# Spec Delta

## ADDED Requirements

### Requirement: Keys do what the playback controls do
While a recording can be used, Space and K SHALL play or pause, L SHALL play, and Left and Right
SHALL step one frame back or forward, each exactly as its control does. Holding Left or Right SHALL
step frame after frame. The keys SHALL work wherever the user last clicked in the window, and SHALL
do nothing while no recording can be used.

#### Scenario: Space plays and pauses
- **WHEN** the user presses Space while the recording is paused, and Space again
- **THEN** the recording plays, then pauses, and the control shows Pause, then Play

#### Scenario: K and L
- **WHEN** the user presses L while the recording is paused, L again, and then K
- **THEN** the recording plays, keeps playing, and then pauses

#### Scenario: Arrow keys step
- **WHEN** the user presses Right and then Left
- **THEN** the recording is paused, the next frame is shown, then the frame that was shown before

#### Scenario: Holding an arrow key
- **WHEN** the user holds Right
- **THEN** one frame after another is shown, each one frame further, until the key is let go or the
  last frame is shown

#### Scenario: Space after clicking a control
- **WHEN** the user clicks Step forward with the pointer and then presses Space
- **THEN** the recording plays, and no second step is taken

#### Scenario: Holding Space
- **WHEN** the user holds Space
- **THEN** the recording changes between playing and paused once, not again and again

#### Scenario: No recording to use
- **WHEN** the user presses Space or an arrow key before a recording is open, while one loads,
  when nothing is open after a recording could not be opened, or while About is shown
- **THEN** nothing plays, nothing moves and no message appears

### Requirement: Keys move along the recording
While a recording can be used, Shift+Left and Shift+Right SHALL move one second back or forward,
stopping at the first and the last frame, and Home and End SHALL go to the first and the last
frame. As with a click on the timeline, a recording that was playing SHALL keep playing from there
and a paused one SHALL stay paused.

#### Scenario: One second forward
- **WHEN** the user presses Shift+Right while paused at 00:00:10.000
- **THEN** the frame nearest 00:00:11.000 is shown and the recording stays paused

#### Scenario: One second back near the start
- **WHEN** the user presses Shift+Left while paused less than one second into the recording
- **THEN** the first frame is shown

#### Scenario: Home and End
- **WHEN** the user presses End and then Home while paused
- **THEN** the last frame is shown, then the first, and the recording stays paused

#### Scenario: Moving while playing
- **WHEN** the user presses Shift+Right while the recording plays
- **THEN** playing continues from one second further
