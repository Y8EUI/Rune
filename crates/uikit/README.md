# rune-uikit

The toolkit every window of `RuneStudio.exe` is made with. Immediate mode: you write the whole page each frame, and every
widget answers at once what the user did with it. A frame runs only when something happened, so a page that is open and
untouched costs nothing. Everything is written in **start and end**, never left and right: Arabic mirrors by itself.

`cargo run -p rune-uikit --example gallery` shows every widget as it is meant to be used; its source is the best example.

```rust
use rune_uikit::*;
use rune_core::text::t;

struct Hello { on: bool, volume: f32, name: String }
impl App for Hello {
    fn frame(&mut self, ui: &mut Ui) {
        ui.col(lay().fill().pad(24.0).gap(12.0), |ui| {
            ui.row(lay().h(34.0).drag_window(), |ui| { ui.title("Rune"); ui.spacer(); ui.caption_buttons(); });
            ui.card(|ui| {
                ui.setting_toggle("Sound on save", "", &mut self.on);
                ui.divider();
                ui.setting("Volume", "Double-click for 100%", |ui| Slider::new(&mut self.volume, 0.0..=2.0).default(1.0).width(220.0).show(ui));
            });
            TextField::new(&mut self.name).hint("Clip name").show(ui);
            if ui.primary(&t("editor.done")).clicked { ui.toast(Toast::good("Saved")); }
        });
    }
}
fn main() -> windows::core::Result<()> { run(WindowOptions::default(), Hello { on: true, volume: 1.0, name: String::new() }) }
```

## The frame

- `run(options, app)`, or `run_with(options, |ui| App::new(ui.waker()))` when the program needs the waker or device first.
- `App`: `frame` (required), `closing` (false keeps the window), `woken` (a `Waker` was used; also runs while minimised),
  `message` (raw Windows messages), `device_lost` (give your own new device).
- A frame may be written **several times before it is shown** (after input, or when a size turned out different). What the
  user did is reported only the first time, so `if clicked { .. }` runs once. Do not count frames, and do no slow work in one.
- Ask for more: `ui.repaint()` (the next one), `ui.repaint_after(ms)` or `ui.repaint_in(seconds)` for a video's next picture (say it again every frame), `ui.waker().wake()` from any
  thread. While minimised or covered no frame runs; `woken` still does. What moves by itself for over a second runs at 60 to 75 frames.
- Never block in a frame. Read files on a thread, keep the result, `wake()`.

## Layout

A box is `ui.row / col / stack / wrap / grid(n, ..) / auto_grid(least, ..)` with a `lay()` and a closure (whose value comes back).

| `lay()` | |
|---|---|
| `.w(px) .h(px) .size(w, h) .min_w .max_w .min_h .max_h .aspect(w/h)` | sizes |
| `.grow()` `.weight(n)` | what is left along the parent's direction |
| `.wide() .tall() .fill()` | all of the parent's width / height |
| `.fit() .fit_w()` | only its content |
| `.gap(px) .pad(px) .pad_xy(x, y) .pads(start, top, end, bottom)` | |
| `.align(Align::..)` across, `.justify(Justify::..)` along, `.center()`, `.me(Align::..)` its own place | |
| `.bg(fill) .radius(px) .stroke(color, w) .shadow(px) .clip() .fade(0..1) .zoom(k) .shift(x, y)` | look |
| `.float(Align, Align)`, `.over()` | out of the flow, over the parent (a badge on a thumbnail) |
| `.drag_window()` | dragging it moves the window |

A **row** centres its children across, a **column** stretches them. `ui.spacer()` takes what is left, `ui.space(px)` is a gap.

- `ui.scroll(lay().grow(), |ui| ..)`: always give it `grow` or a height. `scroll_id(Id::new("x"), ..)` to use `scroll_top` / `scroll_offset`.
- Thousands of items, inside any scroll: `ui.rows(count, height, gap, |ui, i| ..)` and
  `ui.cells(count, least_width, gap, |cell_width| height, |ui, i| ..)`. Only what shows is written. Several may share one scroll (days of a library).
- `ui.splitter(&mut size, least, most, after)` between two parts of a row or column.
- `ui.ltr(|ui| ..)`: left to right whatever the language (timelines, player bars). `ui.rtl()` asks.
- `ui.enabled(on, |ui| ..)`: faded and deaf when off.

**Names.** A widget is known by its place in the code and in its parent. In a list whose items come, go or move, wrap each in
`ui.key(item_id, |ui| ..)`, or its state follows the position instead of the item.

## Widgets

Every one returns a `Response` (`Copy`): `clicked, double_clicked, right_clicked, hovered, down, pressed, changed, entered,
focused, drag_started, dragged, drag_ended, delta, pointer, local(), over, wheel, rect, id`, and `settled()`: the value changed
and the change is over, the moment to **save a setting** (not on every step of a drag).

| | |
|---|---|
| Buttons | `ui.button(s) primary ghost danger link`, `ui.icon_button(icon, name)`, `ui.icon_toggle(icon, name, size, on)`, `Button::new(s).icon(..).end_icon(..).keys("Alt+F8").kind(Kind::..).large().small().wide().grow().enabled(b).busy(b).show(ui)` |
| Choices | `ui.toggle(&mut b)`, `checkbox(&mut b, s)`, `radio(&mut v, this, s)`, `segmented(&mut v, &[(v, s)])`, `segmented_icons / segmented_wide(&mut v, &[(v, icon, s)])`, `tabs`, `nav(&mut page, &[(page, icon, s)])`, `choice_card(chosen, lay, \|ui\| ..)` |
| Numbers | `Slider::new(&mut v, a..=b).step(..).ticks(n).default(v).show_as(&\|v\| ..).from_zero().width(px)`, `NumberField::new(&mut v, a..=b).step(..).decimals(n).unit("px").label("X")`; any number type |
| Text | `TextField::new(&mut s).hint(..).icon(..).search().rows(least, most).secret().ltr().max(n)` |
| Lists | `Dropdown::new(&mut v, &items).search().width(px).hint(..)`, `Dropdown::detailed(&mut v, &[(v, s, about)])` |
| Hotkeys | `HotkeyBox::new(&mut s).taken(conflict)` (settings' own form: `Alt+F8`, `Pad+LB+RB`, `Mouse4`); while `focused`, pause the engine's hotkeys. `ui.key_caps("Alt+F8", None)` |
| Colour | `ColorPicker::new(&mut c).swatches(&[..]).alpha()`, with a screen dropper |
| Page parts | `card, card_in(lay, ..), setting(title, about, \|ui\| control), setting_icon, setting_toggle, section, divider, notice(ToastKind, s), empty(icon, title, about, \|ui\| action), stat(label, value), badge, chip, wordmark(h), caption_buttons()` |
| Progress | `progress(k)`, `progress_ring(k, size)`, `spinner(size, color)` (draws every frame: only for short waits), `meter(level, peak)` |
| Pictures | `Thumb::new(key).lay(..).icon(..).show(ui, move \|\| load())`: `load` runs on a background thread and gives `Pixels`; `ui.asset("brand/x.png", max_w)`, `Image::load / from_bgra` |

Words: `ui.text("..")`, `ui.title / heading / caption`, or `Text::new(s).size(15.0).semi().muted().color(c).mono().wrap().lines(2).center().ltr()`,
with a layout of its own through `ui.text_in(text, lay().grow())`. One line ends in "…" unless told to `wrap`. A string without Arabic
letters reads left to right by itself; paths and combos should still say `.ltr()`.

## Over the page

```rust
let b = ui.button("Menu");
if b.clicked { self.menu = !self.menu; }
ui.menu(&b, &mut self.menu, Side::Below, |m| { if m.item("scissors", "Trim") { .. } m.line(); if m.danger("trash", "Delete") { .. } });
ui.context_menu(&card, |m| ..);                       // right click; keeps itself
ui.popup(&b, &mut self.open, PopupOptions::default(), |ui| ..);
ui.modal(&mut self.dialog, ModalOptions::default(), |ui| ..);   // veil, focus stays inside, Esc closes
if ui.ask(&mut self.sure, Question { title, text, yes, no, danger: true }) { delete(); }
ui.toast(Toast::good("Saved").action("Share", 1));    if ui.toast_action() == Some(1) { .. }
response.tip(ui, "words");                            // tooltip
```
Write a popup or dialog every frame, open or not: it draws nothing while closed. Where the closure also needs `self`, copy the
flag out first (`let mut open = self.menu; .. self.menu = open;`).

## Drawing yourself

`ui.canvas(lay, Sense, |p, r| ..)`. `Painter`'s `0,0` is the box's **left** top corner in every language: use `p.flip(rect)` / `p.flip_x(x)` for what
should mirror. `fill, stroke, circle, ring, line, arc, shadow, svg/polygon + path/path_stroke, icon, text(rect, Text), measure, image, covered,
blurred, image_part, video, clip, fade, turn, zoom, moved, raw`. Fills are a `Color` or a gradient (`Fill::down(a, b)`).
`ui.under(|p| ..)` draws behind the children of the box being written.

`Sense`: `CLICK, DRAG, HOVER, MOVE` (a frame per pointer move), `WHEEL, FOCUS, FILES, DROP`; join with `|`. `ui.sensed_row / sensed_col(lay, sense, |ui, r| ..)`
make a whole box pressable. The pointer's shape over a canvas: `if r.hovered { ui.cursor(Cursor::SizeX) }`, in every frame.

**Video.** Textures must be of the window's device: `ui.d3d()`, or give yours in `WindowOptions::device`. Then
`p.video(&Texture { texture, slice, serial, hdr }, src, rect, radius)`: NV12, P010 or BGRA, any array slice. Change `serial` with every new
picture (its time will do). When `ui.device_epoch()` changes, make your textures anew.

**Motion.** `ui.anim(id, to, ms)`, `anim_from(id, first, to, ms)`, `fade(id, on)`, `spring(id, to)`; name them from the widget: `r.id.with("hover")`.

**Kept state.** `ui.state::<T>(id)`, or `ui.take(id)` / `ui.keep(id, v)` to have `ui` free in between.

## Dragging

- Inside: `ui.drag(&r, "label", || value)` on `Sense::DRAG`; `ui.drag_over::<T>(&r)`, `ui.dropped::<T>(&r)` on `Sense::DROP`.
- Files in: `Sense::FILES`, `ui.files_over(&r)`, `ui.files_dropped(&r)`.
- Files out (to Discord, a folder): `if r.drag_started { ui.drag_files_out(vec![path]); }`

## Keyboard

Tab, Enter, Space, arrows and Esc work by themselves. A page's own: `ui.shortcut(vk, Mods)` (a plain key waits while the user types in a field),
`ui.take_key` (does not wait). Letters are `b'S' as u16`; the rest is in `vk`.

## Colours

`ui.theme` has every token (`bg, surface, text, text2, accent, on_accent, accent_text, danger, field, stroke..`). `ui.theme = Theme::from(&settings.appearance)`
changes them at once. In a custom theme `surface` is see-through: over a video use `flyout` or `panel_solid`. Words in the accent colour are
`accent_text`, words **on** the accent `on_accent`. Never write a colour in a page.

After `text::set_language(..)`, call `ui.language_changed()`.

## Looking at a page without Windows

```rust
render_png(&mut page, 1100.0, 720.0, 1.0, Theme::own(), "page.png")?;      // once it rests
let mut s = Stage::new(1100.0, 720.0, 1.0, Theme::own())?;                   // or by hand
s.settle(&mut page);
let r = s.find("Save").unwrap();                                                // by its words or accessible name
s.click(&mut page, r.center()); s.type_text(&mut page, "abc"); s.key(&mut page, vk::RETURN, Mods::NONE);
println!("{:?}", s.cut_words());                                                // words that did not fit: check German and Russian
s.png("after.png")?;
```
Under Wine: use a clean environment (`env -i HOME=/root PATH=/usr/bin:/bin DISPLAY=.. WINEPREFIX=.. RUNE_ASSETS=.. wine64 ..`), as Wine 9 aborts
with "free(): invalid pointer" in a big one; and a display and prefix of your own, as others run at the same time.
Wine has no layers (round clips are square there), no blur and no video processor; its edges are not smoothed, so `Stage` draws three times as big and shrinks.
