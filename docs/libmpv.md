# How the pinned libmpv works, for whoever changes the player

> This note is a map, not proof: before relying on a claim, read the mpv source and RoughCut's code it points at.

Checked against mpv `afd386480c` (`mpv v0.42.0-269-gafd386480`) and RoughCut `51351c0`.

**Where to read mpv.** `https://raw.githubusercontent.com/mpv-player/mpv/afd386480c/<path>`, with the
paths used below. Never read master: several functions here differ from it. Line numbers are of
this commit and come second; search for the function name.

**What the marks mean.**

- `[S]` read in the source at that commit.
- `[M]` read in the manual (`DOCS/man/*.rst`) or in the comments of `include/mpv/*.h`.
- `[T: name]` a RoughCut test with the real libmpv holds it. All of them are in
  `crates/roughcut/src/without_a_window.rs`. The tests were read for this note, not run.
- `[P]` seen in a run of the pinned DLL with `vo=null` and `ao=null`, on generated clips of 30, 60
  and 120 frames a second. It says nothing about the real video output.
- `[I]` inferred from the lines named. Nobody read it as a statement or saw it happen.

**Files worth opening first.**

| Question | mpv | RoughCut |
|---|---|---|
| order of things in the core | `player/playloop.c`: `run_playloop`, `mp_idle` | `coordinator.rs` |
| events and observed properties | `player/client.c`: `mpv_wait_event`, `send_client_property_changes`, `gen_property_change_event` | `listener.rs`, `news.rs` |
| what a property says | `player/command.c`: `mp_property_<name>` | `commands.rs`, `player.rs` |
| which event re-reads which property | `player/command.c`: table `mp_event_property_change` | `observations_the_window_needs` in `commands.rs` |
| loading and ending a file | `player/loadfile.c`: `play_current_file`, `mp_play_files` | `load_once_the_picture_can_be_drawn` in `coordinator.rs` |
| seeking | `player/playloop.c`: `queue_seek`, `execute_queued_seek`, `mp_seek`; `player/video.c`: `video_output_image` | `seek`, `send_on_its_way` in `coordinator.rs` |
| drawing | `video/out/vo_libmpv.c`, `video/out/vo.c`: `render_frame` | `crates/rc-platform/src/mpv.rs`: `RenderContext`; `crates/roughcut/src/picture.rs` |

`coordinator.rs`, `listener.rs`, `news.rs`, `commands.rs`, `options.rs`, `player.rs`, `timing.rs` and
`recordings.rs` are in `crates/rc-player/src/`.

## 1. The model

**Threads.** Look at `player/client.c: core_thread` (594).

- `mpv_create` starts one core thread. It idles until `mpv_initialize`, then runs `mp_play_files`,
  then `mp_shutdown_clients`. `[S]` `client.c: create_core` (614), `core_thread` (594)
- The video output has a thread of its own. `[S]` `video/out/vo.c: vo_create` (356), `vo_thread` (1468)
- A file is opened on a third thread, `opener`, while the core idles and keeps answering clients.
  `[S]` `loadfile.c: open_demux_thread` (1286), `open_demux_reentrant` (1420)
- Decoding runs on the core thread: a decoder thread exists only with `vd-queue-enable`, which is
  `no` by default and which RoughCut does not set. `[S]` `filters/f_decoder_wrapper.c` (1425),
  `[M]` `options.rst`, `--vd-queue-enable`

**Clients.** Each `mpv_handle` is a client with its own event queue and its own observed properties.
All talk to the same core. `[S]` `client.c: new_client` (260). RoughCut has one client; the tests
add a second one (`another_client` in `crates/rc-platform/src/mpv.rs`). mpv adds weak clients of its
own (drag and drop, and media controls where built in). `[S]` `player/main.c: mp_initialize` (425-429)

**What a synchronous call does.** Look at `misc/dispatch.c: mp_dispatch_lock` (364) and
`mp_dispatch_queue_process` (272).

- `mpv_command`, `mpv_set_property` and `mpv_get_property` run on the *calling* thread, while the
  core thread is held still inside `mp_dispatch_queue_process`. `[S]` `client.c: run_client_command`
  (1125), `run_locked` (1079)
- So a call waits until the core reaches that point, which is once per turn. There is no time limit.
  `[S]` `dispatch.c: mp_dispatch_lock` (379-390). The header says the same: "can take an unbounded
  time". `[M]` `client.h`, "Synchronous vs. asynchronous calls"
- Two calls in a row are not one step. Between them the core may run a whole turn, or several. `[I]`
  from `mp_dispatch_unlock` (402) and the loop in `mp_dispatch_queue_process` (282-318)
- While a client waits for the lock, queued asynchronous work waits behind it. `[S]` `dispatch.c` (283-286)
- `mpv_observe_property` and `mpv_wakeup` take no core lock and do not wait for the core.
  `[S]` `client.c` (1556), (979)

**What can keep the core away from that point.**

- After a load or a seek the core waits for the first frame to be drawn: `vo_wait_frame`, called
  from `player/video.c: write_video` (1363). With the render API that is up to about 200 ms when
  the window does not draw (section 8). `[S]`
- Every `vo_control` and `vo_reconfig2` waits for the video output's thread. `[S]` `vo.c` (743), (723)
- Decoding in one turn, limited by `mp_filter_graph_set_max_run_time(…, 0.1)`. `[S]`
  `loadfile.c: play_current_file` (1861)
- Starting and stopping the sound output. The sound outputs were not read for this note.

**One turn of the playloop**, in this order. `[S]` `playloop.c: run_playloop` (1328)

1. `fill_audio_out_buffers`, then `write_video`: a decoded frame goes to the video output.
2. `handle_playback_restart`: may send `playback-restart`.
3. `handle_playback_time`: sets what `time-pos` reads.
4. `handle_dummy_ticks`, `handle_eof`, `handle_loop_file`, `handle_keep_open`.
5. `execute_queued_seek`: may send `seek`.
6. Leaves here if the file is to stop.
7. `mp_filter_graph_run`: decoding.
8. `mp_wait_events` (54): **first** samples the observed properties, **then** serves the clients.

What follows from that order:

- A `seek` command only queues. The seek starts at step 5 of the next turn, after step 2 of that
  turn. A `playback-restart` of an *earlier* seek can therefore be sent after the command for the
  new one returned. `[I]` RoughCut numbers its seeks because of this:
  `number_the_seek_libmpv_just_took` in `coordinator.rs`. `[T: a_seek_and_a_step_asked_right_after_a_landing_rest_one_frame_from_the_place_sought]`
- A property set by a client is told only after the core has run a turn past step 5, so a number set
  after a seek command is told after that seek was looked at. "Looked at" is not "started": see
  *delayed seeks* in section 5. `[I]`
- While no file plays, or while one is opened or closed, the core runs `mp_idle` (1400) instead:
  clients are served and properties sampled, and no seek is executed. `[S]`

## 2. Events

**The queue.** Look at `client.c: append_event` (734), `send_event` (748), `mpv_wait_event` (912).

- It holds 1000 events per client. `[S]` `new_client` (284)
- When it is full, the new event is dropped and the client is marked `choked`. From then on **every**
  event is dropped until the client has read the queue empty. Then one `event-queue-overflow` comes,
  and after that new events arrive normally. `[S]` `send_event` (757-764), `mpv_wait_event` (934)
- So the 1000 oldest events survive and the newest are lost, and the overflow event is read after
  the survivors. `[S]` `[P]`
- Property changes are not in the queue and are not lost. They are told after the overflow event,
  with their latest value. `[S]` `send_event` (752, before the check for `choked`) `[P]`
- Lost for RoughCut means: a start, an end with its error, or a restart. It hears
  `News::EventsLost` and looks again only at a seek or a step:
  `hear_that_libmpv_lost_events` in `coordinator.rs`.
- mpv writes "Too many events queued." to its log only, which RoughCut does not read. `[S]` (762)

**The events of a file**, in the order they are sent.

| Event | Sent when | Where |
|---|---|---|
| `start-file` | before the file is opened; carries the entry id | `loadfile.c: play_current_file` (1837) |
| `file-loaded` | tracks chosen, decoders opened, before any frame is shown | `play_current_file` (2071) |
| `playback-restart` | first frame and sound are ready | `playloop.c: handle_playback_restart` (1194) |
| `seek` | a seek starts, not when it is asked | `playloop.c: mp_seek` (448) |
| `end-file` | after the decoders and the demuxer are closed; carries entry id, reason, error | `play_current_file` (2208) |
| `idle` | nothing left to play | `playloop.c: idle_loop` (1425) |
| `shutdown` | the core is ending; once per client | `client.c: mp_shutdown_clients` (576), `append_event` (743) |

All `[S]`. Opening a file sends no `seek`. `[P]` `video-reconfig` and `audio-reconfig` come in
between and take places in the queue.

**Reasons in `end-file`.** `[S]` `play_current_file` (2177-2207), `stop` and the rest in `client.h: mpv_end_file_reason`

- `stop`: another `loadfile`, or the `stop` command. No error.
- `error`: `LOADING_FAILED` (-13), `UNKNOWN_FORMAT` (-17), `NOTHING_TO_PLAY` (-16), `VO_INIT_FAILED`
  (-15), `GENERIC` (-20). The code is in the event's data, not in `mpv_event.error`, which is for
  replies only. `[M]` `client.h: mpv_event`. RoughCut: `why_it_ended` in `crates/rc-platform/src/mpv.rs`.
- `eof`: does not come for the last entry while `keep-open=yes` (section 7).
- `quit`: the `quit` command.
- `redirect`: the file was a playlist; its entries replace it, with new ids. `[S]` `transfer_playlist` (1200)

**What is guaranteed about order.**

- Queued events arrive in the order they were sent. `[S]` `append_event` is a ring buffer.
- For one file: `start-file`, then `file-loaded`, then its `seek` and `playback-restart` events, then
  `end-file`. The `end-file` of the old file comes before the `start-file` of the next. `[I]` from
  the order of the calls in `play_current_file` and `mp_play_files` (2288)
- A file that cannot be opened gives `start-file` and `end-file`, with no `file-loaded`. `[S]` `[P]`

**What is not guaranteed.**

- That each `seek` has its own `playback-restart` (section 5).
- That a `playback-restart` or a `seek` was asked for by the client. mpv seeks by itself to refresh
  the picture (`player/misc.c: issue_refresh_seek`, 161) and to find the last frame
  (`playloop.c: seek_to_last_frame`, 964), and restarts without a `seek` event when sound timestamps
  jump (`player/audio.c: fill_audio_out_buffers`, 927-933). `[S]`
- Any order between a queued event and a property change.

**Property changes.** Look at `client.c: send_client_property_changes` (1689) and
`gen_property_change_event` (1805).

- An event marks properties as *perhaps changed*; the table is `command.c: mp_event_property_change`
  (4948). Options and `user-data` are marked when set. The value is read at step 8 of the turn. `[S]`
- All marked properties of a client are read in one pass on the core thread. The pass breaks off and
  is done again when the list of observed properties changes meanwhile. `[S]` (1724-1731)
- `mpv_wait_event` gives queued events first and a property change only when none is queued.
  `[S]` (955-964), `[M]` `client.h: mpv_observe_property`
- Changes are given in a round over the observed properties, going on from where the last one
  stopped, not in the order they happened. `[S]` (1811-1819)
- The value given is the latest sampled one. Several changes become one, a value can be missed, and
  the same value can be told twice: A is told, B is sampled but not read, A is sampled again, and A
  is told again. `[I]` from (1735-1766) and (1821-1831)
- A change that was marked again and not yet sampled is held back. `[S]` (1821)
- A change can be read *before* an event that was caused earlier in the same step. After `stop` or a
  new `loadfile`, `time-pos` was told as unavailable before `end-file`. `[P]` The core samples
  properties while it closes the demuxer, before it sends `end-file`. `[S]`
  `loadfile.c: kill_demuxers_reentrant` (183). RoughCut drops such news with
  `is_about_an_earlier_recording` in `coordinator.rs`.
- The first change after observing always comes, also for a property that is unavailable or does not
  exist. `[S]` (1578, 1738) `[M]` `[P]`
- An unavailable property is told with format `NONE` and no data. `[S]` (1835) `[M]`. RoughCut turns
  that into `News::Other`, which the listener does not pass on: `changed` in `news.rs`, `listener.rs`.
- No change of value means no event, also when a property is set again to what it was. `[S]` (1737, 1759)

**Waking the waiting thread.** `mpv_wakeup` does not guarantee an empty event: if an event is there,
that one is returned and the wakeup is used up. `[S]` `mpv_wait_event` (931, 972) `[M]`. The listener
checks its flag on every round for that reason: `tell_what_libmpv_says_until_told_to_stop` in
`listener.rs`. Only one thread may wait on a handle. `[M]` `client.h: mpv_wait_event`

## 3. The properties the app uses

For each: the getter in `player/command.c`, then what marks it as changed.

**`time-pos`**, `mp_property_time_pos` (887), which calls `playloop.c: get_playback_time` (559).

- Unavailable until `playback_initialized`, which is set just before `file-loaded`, and again once
  the file is being closed. `[S]` `loadfile.c` (2067, 2150)
- Reads 0 from `file-loaded` to the first frame. `[S]` `loadfile.c` (1856) `[P]`
- While a seek runs it reads the **time sought**, kept between 0 and the length. `[S]`
  `get_current_time` (550), `mp_seek` (420) `[P]`
- While the video plays it is the time of the frame last given to the video output. `[S]`
  `handle_playback_time` (1134)
- Once the video has reached its end it follows the **sound**, or the later of the two. `[S]` (1142-1153)
  After a step forward on the last frame of a 6 s clip at 30 fps it read 5.999979; the last frame is
  at 5.966667. `[P]` RoughCut limits what it shows to the last frame: `show_the_position` in
  `coordinator.rs`.
- Re-read only on `tick`, `start-file`, `file-loaded`, `end-file` and `idle`; **not** on
  `playback-restart`. `[S]` table (4949-4956). While paused, ticks come at most every 50 ms and only
  when the loop runs. `[S]` `handle_dummy_ticks` (1120). So the change for a landing can come late;
  RoughCut reads the position itself: `see_whether_what_was_on_its_way_has_landed`.

**`pause`**, a plain option: `mp_property_generic_option` (434).

- Always available, and kept from one file to the next. It is what the user asked, not whether
  anything moves. `[S]` `playloop.c: set_pause_state` (165)
- mpv sets it itself at the end of a file (section 7) and on a frame step (section 6). `[S]`

**`seeking`**, `mp_property_seeking` (1554).

- It is `!restart_complete`. Unavailable until `playback_initialized`. `[S]`
- `yes` from `file-loaded` to the first `playback-restart`. `[S]` `reset_playback_state` (273) `[P]`
- Still `no` after a seek was asked and before it starts. `[I]` from `queue_seek` (458)
- `restart_complete` becomes true in one place only, right before `playback-restart` is sent. `[S]`
  `handle_playback_restart` (1191). A change to `no` without that event means the event was lost or
  has been read already.

**`eof-reached`**, `mp_property_eof_reached` (1543).

- `yes` when both video and sound are at their end. Unavailable until `playback_initialized`. `[S]`
- Re-read on `seek`, `playback-restart`, when the core goes idle or active, and on the events that
  mark everything. `[S]` table (4977, 4978, 4997)
- **While paused, an observer can miss it.** After a paused exact seek to the last frame of a clip with
  sound, a read said `yes`, and no change was told, also not half a second later. `[P]`
- On a clip without sound the same seek left it `no`. `[P]` Look at `video.c: write_video` (1373): the
  early end is set only when there is sound.
- RoughCut also compares the frame number, and that is the part to trust while paused:
  `stands_at_the_end` in `coordinator.rs`.

**`frame-drop-count`**, `mp_property_frame_drop_vo` (810).

- Unavailable without a video chain. `[S]`
- **Goes back to 0 at every seek**, load and change of video size. `[S]` `vo.c: forget_frames` (793,
  line 798), called from `vo_seek_reset` (1632) and `run_reconfig` (706)
- Also counts a frame the window did not draw within 200 ms. `[S]` `vo_libmpv.c: flip_page` (570).
  The manual only says "Frames dropped by VO (when using `--framedrop=vo`)"; follow the source.
- RoughCut's `mpv_dropped=` is the last value heard, so it covers the time since the last seek, not
  the whole recording: `FramesDropped` in `coordinator.rs`.

**`playlist/0/id`**, `do_playlist_entry` (3731).

- The id of the first entry. Ids count up and are never used again in one core. `[S]`
  `common/playlist.c: playlist_insert_at` (75, line 86) `[M]`
- Right after `loadfile <file>` it is the new entry, because the list was cleared first. `[S]`
  `cmd_loadfile` (6568) `[T: the_entry_read_right_after_each_load_is_the_one_libmpv_says_it_starts]`
- Not there after `stop`, which clears the list; still there after a file that failed. `[S]`
  `cmd_stop` (6732), `[P]`

**`playlist/N/playing`** and **`playlist-playing-pos`**, `do_playlist_entry` (3740),
`mp_property_playlist_playing_pos` (3675).

- True for the entry being opened, played or closed. `[S]` `mpctx->playing` is set right after
  `start-file` is sent and cleared right after `end-file`; clients are not served in between.
  `loadfile.c` (1837, 1870, 2208, 2217) `[M]`
- When not true it is **unavailable** (-10), not `no`. `[S]` `options/m_property.c` (571)
- For a loaded entry that has not started: unavailable. That is how to ask "did my file start?". `[I]`
- After a `loadfile` the old file is no longer in the list, so while it closes no entry is playing and
  `playlist-playing-pos` is -1. `[S]` `common/playlist.c: playlist_entry_to_index` (378) `[M]` `[P]`
- RoughCut does not read these two today.

**`idle-active`**, `mp_property_idle` (1525). Read by the tests only.

- It is `stop_play == PT_STOP`: nothing is to be played next. The manual says "if no file is loaded";
  follow the source.
- After `loadfile` it is `no` at once, and stays `no` until the file has ended. It does **not** say
  `yes` between the command and the start. `[S]` `loadfile.c: mp_set_playlist_entry` (2353),
  `mp_play_files` (2331) `[P]`
- After a file that could not be opened it becomes `yes` once `end-file` was sent. `[S]` (2331) `[P]`
- After `stop` it is `yes` **at once**, while the file is still being closed. `[S]` `cmd_stop` (6748) `[P]`
  `wait_until_libmpv_has_nothing_loaded` in the tests therefore proves that a stop was taken, not
  that the file is gone.

**`video-dec-params/w`**, `mp_property_dec_imgparams` (2728).

- Available once the decoder gave its first frame, and it stays so through later seeks. `[S]`
  `filters/f_decoder_wrapper.c: process_output_frame` (921), `fix_image_params` (635). It says "a frame
  was decoded once", not "there is a picture here".
- Unavailable without a video chain or a decoder: also after the render context was freed. `[S]`
  (2734), `client.c: do_kill` (2163)
- RoughCut asks once, at the first landing: `stop_if_libmpv_has_no_picture` in `coordinator.rs`.
  `[T: a_recording_whose_video_is_noise_brings_the_one_before_it_back_on_its_frame]`

**`user-data/…`**, `mp_property_udata` (4553).

- Belongs to the core, is shared by all clients, and stays from one file to the next. `[S]` (4573) `[M]`
- A key nobody set gives an error, told to an observer as format `NONE`. `[S]` `do_op_udata` (4515)
- Setting it marks only observers whose path is the same, above or below. `[S]` (4447),
  `client.c: property_shared_prefix` (1614)
- Setting the same value again tells nothing, so a mark has to differ each time. `[S]` `client.c` (1737)
- RoughCut: `user-data/roughcut-newest-seek` in `commands.rs`; the tests add
  `user-data/roughcut-turns-asked-of-the-playloop`.

**`mpv-version`** is read once at the start: `started` in `crates/rc-platform/src/mpv.rs`.

## 4. Loading a file

RoughCut sends `loadfile <path>` without a flag, which is `replace`. `[S]` `command.c: get_load_action`
(6535). Start reading at `command.c: cmd_loadfile` (6568), then `loadfile.c: play_current_file` (1819).

1. **The command** clears the playlist, adds the entry with a new id, makes it the current one and sets
   `stop_play`. Then it returns. The old file is still loaded. `[S]` `[M]` `input.rst`, `loadfile`
2. **The old file closes**: video and sound chain go, the demuxer is closed while clients are served,
   `end-file` with reason `stop` is sent. `[S]` `play_current_file` (2125-2208)
3. **`start-file`** is sent, then the entry counts as playing. `[S]` (1837, 1870)
4. **The file is opened** on the `opener` thread. `[S]` `open_demux_reentrant` (1379)
5. **Tracks are chosen and decoders opened.** `[S]` (1976-2040)
6. `playback_initialized` is set and **`file-loaded`** is sent. `[S]` (2067-2071)
7. The playloop decodes until the first frame and the sound are ready; then **`playback-restart`**. `[S]`

What a caller sees in between:

- From step 1 until the old file is closed, `time-pos`, `seeking` and `eof-reached` can still answer
  **about the old file**, and a `seek` can be accepted and is then thrown away. `[I]` from
  `playback_initialized` being cleared only at (2150), and `mpctx->seek` at (1857). How long that
  lasts depends on timing.
- From then until `file-loaded` those properties are unavailable, and `seek` and `frame-step` fail
  with `MPV_ERROR_COMMAND` (-12). `[S]` `cmd_seek` (6086), `cmd_frame_step` (6299) `[P]`
- RoughCut asks nothing of a recording before its first landing:
  `no_frame_of_the_recording_was_shown_yet` in `coordinator.rs`.
  `[T: a_recording_opened_while_a_seek_in_another_is_on_its_way_rests_on_its_first_frame]`

**When the file cannot be opened**: `start-file`, then `end-file` with reason `error`. The code is
`UNKNOWN_FORMAT` when no demuxer took it, otherwise `LOADING_FAILED`. `[S]` `open_demux_thread`
(1321-1325). Then `idle`. Nothing of the file before comes back by itself.
`[T: a_file_that_will_not_play_brings_the_recording_before_it_back_on_the_frame_it_stood_on]`

**Pause.** RoughCut sets `pause=yes` before the load; the option holds for the new file. `[S]`
`reset_playback_state` (280). `[T: a_recording_opened_while_another_plays_rests_on_its_first_frame_and_does_not_play]`

**Without a render context** the video output cannot start: the video track is dropped, and a file
with sound plays on as sound only. `[S]` `vo_libmpv.c: preinit` (755), `video.c: reinit_video_chain_src`
(283-289), `player/misc.c: error_on_track` (257). RoughCut waits for the context first:
`load_once_the_picture_can_be_drawn`.

## 5. Seeking

**Asking.** `cmd_seek` (6074) checks the flags and calls `playloop.c: queue_seek` (458). There is one
place for a waiting seek.

- An absolute seek or a frame step replaces whatever waits. Relative seeks add up. `[S]` (470-497)
- Success of the command means "queued", not "done". `[S]`
- A replaced seek never starts: it gives no `seek` and no `playback-restart`. `[I]`

**Starting.** `execute_queued_seek` (501), once per turn.

- **Delayed seeks.** The `seek` command sets `MPSEEK_FLAG_DELAY`. Within 0.3 s of the start of the
  seek before it, the new one waits until the video of that seek is ready; an exact seek after an
  exact one waits for the full restart when there is sound. `[S]` (511-523), `cmd_seek` (6115)
- A frame step has no such flag and starts at the next turn. `[S]` `add_step_frame` (226)
- A keyframe seek does not wait for an exact one: it cuts it short. `[S]` (506)
- So RoughCut's `News::BeganTheSeeksUpTo(n)` can come while seek `n` still waits. `[I]` It is still
  sound, because a seek is only held back while `seeking` is `yes`, and the coordinator reads
  `seeking` as well: `see_whether_what_was_on_its_way_has_landed`. Keep the two together.

**The seek itself.** `mp_seek` (294): moves the demuxer, drops all frames and sound, sets
`restart_complete = false`, sends `seek`. If the demuxer refuses, nothing is sent and nothing changes.
`[S]` (382-388)

- `absolute+keyframes`: shows the keyframe at or before the time. `[S]` `mp_seek` (338) `[M]` `[P]`
- `absolute+exact`: goes to a keyframe before the time and decodes up to it. `[S]` (355-440) `[M]`
- **The tolerance is 5 ms.** An exact seek shows the first frame whose time is at or after
  `target - 0.005`. `[S]` `video.c: video_output_image` (524, 579)
- RoughCut aims half a frame before the frame it wants: `seek_time_for_frame` in `timing.rs`. Above 100
  frames a second half a frame is less than 5 ms, so the frame **before** is taken. On a clip of 120
  fps every such seek landed one frame early; at 30 and 60 fps none did. `[P]`
- If the target is after the last frame, the last decoded frame is used. `[S]` `video_output_image` (605-611)

**While it runs.** `time-pos` reads the target, `seeking` is `yes`, the picture stays the old one.

**Landing.** `handle_playback_restart` (1159) waits until video **and** sound are ready.

- With a real video output the first frame has been drawn by then, or 200 ms have passed. `[S]`
  `video.c: write_video` (1363), `vo_libmpv.c: flip_page` (523)
- **A seek may get no restart of its own.** If another seek waits when the picture is ready and the file
  has sound, the next seek starts at once and no `playback-restart` is sent for the first. `[S]`
  (1179-1184)
- Without sound the restart is sent and the waiting seek starts later in the same turn, so `seeking` is
  `yes` again before anyone can read it. `[I]` from the order in `run_playloop`

**While paused** all of this works the same; pausing stops only frames after the first. `[S]` `video.c:
write_video` (1127), `player/core.h: playback_status` (225).
`[T: a_paused_seek_shows_exactly_the_frame_asked_for_and_steps_show_its_neighbours]`

**To the end or past it.**

- Exact: shows the last frame. Video counts as ended at once when the file has sound. `[S]` `write_video` (1373)
- Keyframes: a seek to 100 s in a 6 s clip showed the last keyframe, at 4 s, not the last frame. `[P]`
  The manual says that with `keep-open` such a seek "will attempt to seek to the last frame"; the
  source does that only when the seek gave no frame at all. `[S]` `handle_keep_open` (1002)

## 6. Frame stepping

RoughCut uses `frame-step 1 seek` and `frame-step -1 seek`. Look at `command.c: cmd_frame_step` (6291)
and `playloop.c: add_step_frame` (217).

- `frame-back-step` is the same as `frame-step -1 seek`. `[S]` (6296) `[M]`
- With `seek`, both directions are an exact seek: the same `seek` and `playback-restart` events come.
  `[S]` `add_step_frame` (226) `[P]` Without it, a step forward unpauses, plays one frame and pauses
  again. `[S]` (221-223)
- A step sets `pause=yes`. `[S]` (227)
- **Dropped without an error** while an exact seek or another step runs (`hrseek_active`). The command
  succeeds, nothing is queued, and pause is **not** set either. `[S]` (225)
- **Also nothing, without an error**, when there is no video. `[S]` (219)
- **Not dropped, and unsafe, when no frame was shown since the last reset.** The step reads
  `past_frames[num_past_frames - 1]`, and after every seek `num_past_frames` is 0 until a frame is
  shown. `[S]` `calculate_framestep_pts` (284), `video.c: reset_video_state` (117)
  - Before the first frame ever, `past_frames` is a null pointer: the process crashes. Later it reads
    memory before the array. `[I]`
  - This happens with a step during a *keyframe* seek or right after `file-loaded`, where
    `hrseek_active` is false, and after a landing that gave no frame. `[I]`
  - A step in a recording whose decoder gave no frame has ended the process with an access
    violation; this is the likely cause. `[I]`
  - RoughCut keeps steps until the seek landed: `take_a_step_that_waits` in `coordinator.rs`. That does
    not cover a landing without a frame.

**Where a step goes.**

- Back: to the last frame strictly before `time-pos`. `[S]` `calculate_framestep_pts` (289),
  `video_output_image` (524, 585)
- Forward: to `time-pos` plus one frame duration, with the 5 ms tolerance. The duration is that of the
  oldest frame mpv remembers, called a "crude guess" in the source. `[S]` (287-291)

**At the ends.**

- Back on the first frame: shows the first frame again, with the usual events. `[I]` from
  `video_output_image` (586-591). RoughCut does not send it.
- Forward on the last frame: shows the last frame again, and `time-pos` can then be past it. `[P]`
  RoughCut does not send it.
- Back where `time-pos` is past the last frame (the sound is longer) goes to the last frame, not to the
  one before. `[I]` RoughCut seeks there instead: `take_a_step_that_waits`.
  `[T: played_to_its_end_the_recording_rests_on_its_last_frame_and_play_starts_it_again]`

**Two steps in a row** do not add up: the second replaces the first or is dropped. `[S]` `queue_seek`
(485-493). `[T: steps_asked_a_few_milliseconds_apart_each_move_the_picture_one_frame]` holds RoughCut's
one-by-one sending.

## 7. Pause and the end of the file

Options set in `at_start` in `options.rs`; the ones that matter here are `keep-open=yes`, `idle=yes` and
`pause=yes`. `keep-open-pause` is `yes` by default. `[S]` `options/options.c` (1079)

Look at `playloop.c: handle_eof` (1281) and `handle_keep_open` (993).

- Played to its end, the file is **not** closed and there is **no `end-file`**. mpv keeps the last frame
  and sets `pause=yes`, possibly some turns later, while the sound output is still playing. `[S]`
  (998-1012) `[M]`
- What to listen for is `eof-reached` and `pause`. They come as property changes, in either order.
- This also holds for a file that showed nothing at all (section 10).
- While paused on a frame, mpv does not act on the end. `[S]` `handle_eof` (1289)
- `pause=no` at the end: mpv pauses again at once. `[S]` `handle_eof`, `handle_keep_open` `[P]` An observer
  may see nothing of it, because both changes fall together. `[I]`
- To play again, seek away first. A waiting seek keeps `handle_eof` from acting. `[S]` (1283). RoughCut
  sends the seek to the beginning and then `pause=no`: `play` in `coordinator.rs`.

## 8. The render API

Contract: `include/mpv/render.h`, "Threading" (64). Code: `video/out/vo_libmpv.c`. No RoughCut test
covers this path, and the runs for this note did not either.

**Life.**

- One context per core, made before the file is loaded, freed before the core is destroyed. `[M]`
  `render.h` (120-135). If it still exists when the core is destroyed, mpv calls `abort()` and the
  process ends. `[S]` `client.c: mp_clients_destroy` (197). RoughCut never lets go of the player in that
  case: `InOrder` in `crates/rc-platform/src/mpv.rs`.
- RoughCut names no renderer, so mpv tries `gpu-next` and falls back to `gpu`. `[S]`
  `mpv_render_context_create` (193-212) `[M]` `render.h: MPV_RENDER_PARAM_RENDERER`. Which one it gets is
  told only in mpv's verbose log.
- RoughCut does not set `ADVANCED_CONTROL`. Without it, `mpv_render_context_update` is optional. `[M]` (693)

**Threads.** For OpenGL, every `mpv_render_*` call needs the same context current, one call at a time,
and none from inside the update callback. `[M]` (71-80). The render thread should not wait for other
libmpv calls, directly or through a lock. `[M]` (81-92). Safe from it: `mpv_observe_property`,
`mpv_wakeup`, and `mpv_wait_event` with timeout 0. `[M]` `client.h`

**The calls.**

| Call | Can wait for | Limit |
|---|---|---|
| `update` (454) | the context's lock, held briefly | none written |
| `render` (348) | its frame's display time: `present_count` (436) | **none in the code** |
| `report_swap` (444) | the context's lock, held briefly | none written |
| `set_update_callback` (242) | a callback that is running; calls the new one at once | none written |
| `free` (264) | the core and the video output to let go (282-298) | **none in the code** |

All `[S]`.

- `render` is let go by the video output's thread, which sleeps until the frame is due and then calls
  `flip_page`. `[S]` `vo.c: render_frame` (1337-1346). With `video-timing-offset=0` a frame is handed over
  only when it is due, so the wait is short. `[I]` from `vo_is_ready_for_frame` (951) `[M]` `options.rst`
- The timeouts the header speaks of are on **mpv's** side: they free the core, not the caller.
  `[S]` `flip_page` (523)

**The update callback** runs on mpv's threads with a lock held, so it must return quickly and call
nothing of libmpv. `[S]` `update` (124) `[M]` (668). RoughCut only posts to Slint's event loop:
`asking_for_a_redraw_and_calling_nothing_of_libmpv` in `picture.rs`.

**What mpv does when the window does not draw.** `flip_page` (523) waits up to 200 ms in all: until the
frame was rendered, then until a swap was reported, if one ever was. Then it goes on, keeps the frame for
the next `render`, and counts it as dropped. `[S]` Since the core waits for the first frame after each
seek (section 1), a window that does not draw makes every seek, and every call that follows it, up to
about 200 ms slower. `[I]`

**Freeing** tells the core to close the video output and waits. `[S]` `mpv_render_context_free` (280-298),
`client.c: do_kill` (2163). If a file is playing, its video track is dropped; without sound the file ends
with an error. `[S]` `error_on_track` (257). `video-dec-params/w` is then unavailable, which looks like a
recording without a picture.

## 9. Shutting down

Look at `client.c: mp_destroy_client` (429) and `mp_shutdown_clients` (548).

- **`quit`** sets a flag and returns. The file ends with reason `quit`, then every client gets `shutdown`.
  `[S]` `command.c: cmd_quit` (6326). Like any command it first waits for the core.
- After `shutdown` the core still serves calls. The header says "most requests will fail"; the source has
  no such check, but nothing plays any more. `[S]` `mp_shutdown_clients` (577), `run_client_command` (1129)
- **`mpv_destroy`** on one of several clients waits only for that client's own asynchronous requests. On
  the last strong client it ends the core as below. `[S]` (456-461, 495-533)
- **`mpv_terminate_destroy`** sends `quit`, lets go of its own handle, waits for the core thread to end,
  and then destroys the player. The core thread ends only when **all other clients** are gone. `[S]`
  (439, 516-533), `mp_shutdown_clients` (561) `[M]`

**What can hang**, all without a limit:

- Another client that is not destroyed. In the tests a second client keeps the first alive, so it goes
  first: `Owns::AClientOf` in `crates/rc-platform/src/mpv.rs`.
- A core that does not come round: see section 1.
- The `opener` thread, which is joined. `[S]` `loadfile.c: cancel_open` (1333), called at (2337)
- Work on worker threads; it is aborted after 2 s, and the wait goes on. `[S]` `mp_shutdown_clients` (552-574)

RoughCut: dropping `Player` sends `quit` (`player.rs`); the last `Commands` or `Events` to go calls
`mpv_terminate_destroy`, on whatever thread that is (`Drop for Core` in `mpv.rs`). The limits are
outside: `LONGEST_WAIT_FOR_THE_PLAYER` and the watchdog in `crates/roughcut/src/app/`.

## 10. Files that cannot be decoded

`stop-playback-on-init-failure` is `no` by default in this build and RoughCut does not set it. `[M]`
`options.rst` (565). Look at `player/misc.c: error_on_track` (257).

**No decoder opens for the video.** `[S]` `video.c: init_video_decoder` (176), `reinit_video_chain_src` (271)

- With sound: the video track is dropped, `file-loaded` and `playback-restart` come, sound plays.
  `video-dec-params/w` is unavailable. No error is told.
  `[T: a_recording_whose_video_no_decoder_knows_brings_the_one_before_it_back_on_its_frame]`
- Without sound: `end-file` with `NOTHING_TO_PLAY`, before any `file-loaded`. `[S]` `loadfile.c` (2051)

**The decoder opens and gives no frame.** mpv reads the video to its end first. `[I]`

- With sound: `file-loaded`, `playback-restart`, `seeking=no`, `eof-reached=no`, `video-dec-params/w`
  unavailable, video track still selected. `[P]`
- Without sound: `file-loaded`, `playback-restart`, then `seek` and a second `playback-restart` while mpv
  looks for the last frame. **No `end-file` and no error**: `keep-open` holds the empty file open. `[P]`
  `[S]` `handle_keep_open` (1002)
- So with `keep-open=yes`, "no error" does not mean "there is a picture". The only sign is
  `video-dec-params/w`. RoughCut: `stop_if_libmpv_has_no_picture`.
- Do not step in such a file (section 6).

**A decoder that fails later** in the file is not told by any event or by `video-dec-params/w`. A seek into
that part can land without a frame. `[I]`

## 11. Traps

Each with the place in RoughCut that depends on it.

1. **Frame rates of 100 and more: exact seeks land one frame early**, because of mpv's 5 ms tolerance.
   `seek_time_for_frame` in `timing.rs`; every exact seek in `coordinator.rs`. *Not handled today.* (5)
2. **A step with no frame shown since the last reset** reads outside mpv's memory. `take_a_step_that_waits`
   holds steps back during a seek, but not after a landing without a frame. (6)
3. **Success of `seek` or `frame-step` means queued or silently dropped.** `send_on_its_way`,
   `number_the_seek_libmpv_just_took`. (5, 6)
4. **A `playback-restart` is not proof that the newest seek landed**, and a seek may get none. Ask
   `seeking`, and know that the newest seek was taken. `hear_of_a_restart`,
   `hear_that_libmpv_began_the_seeks_up_to`. (5)
5. **After `loadfile`, reads can still be about the old file.** Wait for the new entry's `start-file`.
   `ItsStart`, `is_about_an_earlier_recording`. (4)
6. **A lost `start-file`, `end-file` or `playback-restart` during a load is never told again.**
   `hear_that_libmpv_lost_events` looks only at seeks and steps. To find out:
   `playlist/0/playing` says the file started, `seeking=no` says it landed, and `idle-active=yes` after a
   `loadfile` with no `stop` since says it has ended. (2, 3)
7. **`idle-active=yes` right after `stop` does not mean the file is closed.**
   `wait_until_libmpv_has_nothing_loaded` in the tests. (3)
8. **`eof-reached` is not always told while paused.** `News::EndReached`, `stands_at_the_end`. (3)
9. **`time-pos` can be past the last frame, and is the target during a seek.** `show_the_position`,
   `hear_of_a_position`, `time_sought_that_libmpv_may_still_tell`. (3)
10. **`frame-drop-count` starts again at every seek.** `FramesDropped`. (3)
11. **Property changes and events have no common order**, and a value can be skipped or told twice. All of
    `hear` in `coordinator.rs`; the waits for rest in the tests. (2)
12. **Setting a property to the same value tells nothing.** Marks such as `NEWEST_SEEK` must differ each
    time; the number is carried from one recording to the next in `Carried`. (3)
13. **The end of a file gives no `end-file`, and neither does a file without a single frame.** `Trouble` in
    `news.rs`, `stop_if_libmpv_has_no_picture`. (7, 10)
14. **`render` and `free` have no time limit of their own.** `let_libmpv_draw` and
    `free_the_render_context` in `picture.rs`. (8)
15. **A window that does not draw slows the core down**, up to 200 ms per seek, and adds to
    `frame-drop-count`. `report_the_swap` in `picture.rs`. (8)
16. **Destroying the player with the render context alive ends the process.** `InOrder` in
    `crates/rc-platform/src/mpv.rs`. (8)
17. **`mpv_terminate_destroy` waits for every other client.** `Owns` in `crates/rc-platform/src/mpv.rs`. (9)

## Not answered

- **The longest time the core can be away** (section 1). The sound outputs, the graphics drivers and file
  reading on Windows were not read.
- **Which renderer RoughCut gets** on Slint's OpenGL context (section 8). `gpu-next` is tried first; whether
  it starts depends on the driver.
- **Whether the drawing itself can block** inside OpenGL (section 8). The renderers were not read.
- **How long `render` waits with the real video output**, and everything else in section 8, was read and
  not run.
- **A landing without a frame in the damaged part of a recording** (sections 6 and 10): read, not run.
