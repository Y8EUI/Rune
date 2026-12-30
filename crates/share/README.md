# rune-share

A library for `RuneStudio.exe`: makes the file a place takes and sends it there. No window of its own except the sites' pages. Every
call returns at once unless said otherwise; the rules (sizes, crop, captions, names) are in `rune_core::share_plan`.

## Jobs
Long work is a `Job<T>` on its own thread. `Clone` it freely; dropping it does not stop it.

```rust
let job = prepare::make(m);
job.on_change(move || window.wake());      // any thread; once now, then at each whole percent, status and the end
job.progress();                            // 0.0 to 1.0
job.status();                              // a text key, "" when only the progress says it
job.cancel();
if let Some(r) = job.result() { .. }       // Result<T, ShareError>; ShareError { key: a text key for the user, detail: for the log }
```
`ShareError::is_cancelled()` is not a failure to show.

## A share, start to end
```rust
let clip = prepare::look(&path)?;                                    // reads the disk: on a work thread
let spec = share_plan::spec(site, premium);                          // or copy_spec(mb)
let (start, end) = share_plan::default_trim(clip.seconds, spec.seconds);
let shape = Shape::Crop(0.5);                                        // or Whole, Blurred
let size = share_plan::default_size(&spec, end - start, &clip, shape);
let plan = share_plan::plan(&spec, start, end - start, &clip, shape, size.side);
let job = prepare::make(Make { clip: path, plan, most: spec.bytes, sound: vec![0], to: To::Site(site) });
let file = job.result();                                             // Prepared { path, bytes, how }
let post = sites::publish(Post { site, file: file.path, caption });
```
`share.err.tooLong`: offer `share_plan::seconds_that_fit`. The same cut asked again gives the file already made.

| Module | For |
|---|---|
| `prepare` | `make`, `picture` (a screenshot under a site's limit), `gif`, `for_phone`, `look`; `clean()` once at the start, on a work thread |
| `phone` | `PhoneServer::start(files, title)`: `url()`, `qr()`, `step()`, `on_change`; dropping it ends it. `phone::qr(text)` for a link |
| `link` | `upload(file)` to Streamable; `remember` the link with its cut, `of(clip)` offers the live one again |
| `sites` | `publish`, `sign_in`, `sign_out`, `sign_out_all`, `check`, `last_known`, `everywhere`, `reveal`, `asks_again`, `available` |
| `files` | `copy_files`, `copy_picture`, `copy_text`, `reveal`, `drag` |
| `cloud` | `folders`, `of(folder)`, `is_local`, `free`, `saved` |
| `update` | `due`, `check`, `known`, `download`, `install` |

## Things to know
- `sites`: the user presses X's Post and YouTube's Publish; a sign-in or a "are you a person" check is always the user's, in the window
  that comes up. `Outcome { posted: false }` leaves the window open for them: do not end the program while `sites::has_windows()`.
  Keep `Outcome::premium` in the settings. A title for YouTube: `share_plan::youtube_title`. Without the WebView2 runtime
  (`sites::available()`), open `sites::own_browser(site, caption)` instead.
- The sign-ins are the browser profile in `<local data>\WebView`; Rune never sees a password. The page, its popups and codes are
  kept out of screen captures.
- `update::install` refuses during a recording (`update.waiting`); after `Ok`, close the program.
- `assets/webview/WebView2Loader.dll` (Microsoft's, SDK 1.0.3800, licence in `licenses/WebView2-SDK-LICENSE.txt`) must ship.
