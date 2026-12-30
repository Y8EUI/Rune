# rune-editor

`rune_core::edit` is the model (pure, tested on Linux). This crate draws it, plays it, records into it and writes it to a file.
The window (`src/ui`) keeps a `History`, changes it with the model's functions and hands the newest `Arc<Project>` to the `Player`.

## A session

```rust
let gpu = rune_media::Gpu::new(None)?;                       // rune_media::startup() first
let (project, about) = files::open(&gpu, clip)?;               // a draft instead: Drafts::standard().load(clip, seconds), then give it project.pointer
let mut history = History::new(project);
let player = Player::new(&gpu, history.now().clone(), (w, h), wake)?;   // wake: any thread; ask the window to paint
history.push(history.now().split_at(t).unwrap());              // one step to undo
history.amend("volume", history.now().with_parts(&[i], |k| k.levels.level[0] = v)); // a drag: one step; history.settle() when let go
player.set_project(history.now().clone());                     // after every change, undo and redo too (compare history.version)
if history.unsaved() { drafts.save(clip, history.now())?; history.mark_saved(); }   // about a second after the last change, and on closing
```
`files::source` reads a file to add: `project.with_source(s)` puts it after the last part, `project.new_video(&s, playhead)` over the clip.
A picture (screenshot) is a `Source { still: true, seconds: 0. }`: `project.is_picture()`, no timeline; save it with `Stills::save`.

## Time
Drawn items and markers are in **source** seconds (all files end to end), sounds and the playhead in **edit** seconds.
`to_source`, `to_output`, `bar(item)` (a bar's place on the timeline), `part_at_output(i)`, `part_seconds(i)`, `meetings()` (cuts and transitions).
Geometry is 0..1 of the frame (`project.aspect()`, `project.size()`).

## What each tool calls (`Project`, all return a new one)
| | |
|---|---|
| Parts | `split_at` `trim_at` (Q/W) `with_part_edge` `part_moved` `without_parts(ripple)` `freeze_at` `with_transition` `with_parts(speed, ramp, reversed, hold, levels, look, zoom: zoom::fit(box), follow)` |
| Items | `with(Item::new(..))` `without` `changed` `split_item` `with_bars_moved` `with_bar_edges` `pasted` `duplicated` `with_sounds` `new_image` `new_video` `new_item_time` |
| Tracks | `with_track(id, eye/lock/mute/name)` `moved_to` `moved_to_new` `reordered`; draw them in `tracks` order, the first on top |
| On the picture | `item_at(point)` `Item::{bounds, moved, with_bounds, with_pose, unposed, pose_at}` `Matrix::pose` `resize` |
| Keys | `Item::{with_key, without_key, key_near}`; `with_pose` makes a key when the property has some; `Prop::Volume` for sounds |
| Sound | `detach_sound` / `attach_sound` (unlink, link) `split_track` `with_piece_level` `Item::faded` `sound.{levels, clean, even, fade_in, fade_out}` |
| Whole clip | `with_look` `adjust` `reframed(\|p\| p.frame / turn / crop)` (keeps items on their pictures) `with_marker` |
| Snapping | `snap_marks(moving, playhead)` with `snap` / `snap_delta`; `jump` for Up and Down |

`Frame.camera` is not kept in drafts: set it to `library::camera_of(clip)` when `FrameKind::Camera` is chosen or a draft with it opens.
A text's box: `Letters::new()?.text_box(&text, (w, h), most)`, also on the window's thread. `Letters::fonts()` for a list that shows each font in itself.
Sounds and fonts: `edit::{SOUNDS, fonts_for}`; a project keeps `kairos:sound/x`, `edit::resolve` is its file.

## Player
`play` `pause` `toggle` `seek` (call it for every move of a drag: the newest wins, always exact) `step(±1)` `set_speed` `set_volume` `set_size` (the pixels it is shown at) `hide(&[id])` (a text being typed in place) `time` `playing`.
`shown()` is the newest picture: hold the `Shown` while it is on the screen. It lies on the player's device; the window opens
`shown.target.handle()` once a texture (`OpenSharedResource`, keep it by `Arc::as_ptr(&shown.target)`), it is finished when it is handed out.
`lost()`: make a new `Gpu` and `Player`. Paused for 20 s it lets go of decoders, sound card and textures by itself.

## Voice-over
`let take = sound::Take::start(mic, &drafts.takes(clip)?.join("1.wav"))?; player.play();` … `level()` … `let from = player.time_at(take.first()?)`
(ask while it plays), `let (file, seconds) = take.stop()?`, then an `Item::new(from, from + seconds, What::Sound(Sound { kind: SoundKind::Voice, .. }))`.
When `from` is before 0, start at 0 with `Sound.from = -from`.

## Others
- `sound::Waveforms::new(wake).get(file, stream)` → `Peaks::between(a, b)` in seconds of the file; none until ready.
- `Export::start(project, choice, about, wake)`: `progress` `left` `encoder` `cancel` `outcome`. Sizes and rates to offer: `project.export_sizes()`, `export_rates()`, `export_bytes()`.
  A choice with `replace` onto the clip itself: drop the `Player` first, it holds the file.
- `still::Stills` (its own thread): the looks', effects' and transitions' little previews.

## Tests
`cargo test -p rune-editor` under Wine. `RUNE_TEST_OUT=<folder>` keeps every drawn picture as `name-WxH.bgra`. Wine decodes no video here:
the decoders' queue and the player are tested with a made-up reader, and `a_real_file_is_right_everywhere` waits for a real Windows:
`ffmpeg -f lavfi -i "color=black:s=640x360:r=60:d=6,format=yuv420p,geq=lum='40+mod(N,160)':cb=128:cr=128" -c:v libx264 -g 60 -bf 2 -qp 4 grey.mp4`,
`RUNE_TEST_CLIP=grey.mp4 cargo test -p rune-editor -- --ignored`.

## Pictures of the window
`RUNE_TEST_OUT=<folder> RUNE_DEMO=studio-ar,export cargo test -p rune-editor ui_pictures -- --ignored` draws the window with made-up media
(`src/ui/demo.rs`; no `RUNE_DEMO`: all of them). `RUNE_DEMO_PICTURE=<png>` is the clip's picture.
