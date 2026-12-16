# One storage root, and a first-launch setup: design (stage 1, for review)

Status: 2026-12-16, the User's answers in (section 10). Built: the setup, the connected folders
and the move (section 11 says where the build differs). Not open to people yet:
`setup::READY_FOR_PEOPLE` is true in tests only. Shares only section 5's functions with the
two-way sharing (`docs/two-way-sharing-design.md`).

## 0. Where things are stored today

| What | Decided in | Default today |
|---|---|---|
| Recordings | `Settings::recordings_dir`, `dirs::recordings()` | `~/Music/Fades/Recordings`; iOS `<data>/Music/Recordings` |
| Recorded sets (`.fset`) | `App::sets_dir()` (`app/set_recording.rs`) = recordings + `set_file::FOLDER` | `.../Recordings/Sets` |
| Samples, sample sets | `Settings::samples_dir`, `sets_dir` | `~/Music/Fades/Samples`, `Sample Sets` |
| Stems | `Settings::stems_dir`, `stems::default_dir()`, `stems_beside_track` | `~/Music/Fades/Stems` (iOS: cache only, `stems::KEEPS_FILES`) |
| Stem cache | `realtime_stems::cache_dir()` | `<data>/stem-cache` |
| Received music | `received/destination.rs` (`destination`, `default_folder`, `default_root`), `received/sweep.rs` (`Job::default_root`), `sync_host/placing.rs` | a collection's `receive` mark, else its first folder, else `<default root>/<Collection>`; then `/<sender>/<sender's place>` |
| Default root for the above | `destination::default_root()` | `~/Music/Fades`; iOS `<container>/Documents` |
| Copies of picked folders (iOS) | `storage::imports_dir()`, `pick_music_folders` | `<container>/Documents/Imported/<name>` |
| Folder choices offered | `folder_choices.rs` (`Places`, `Kind`) | "In Fades", collection folders, drives, "Other folder…" |
| Music received before | `received/moving.rs` + `prefs/received_move.rs` (one-time move, dry run, log, undo) | `<imports>/Fades Sync/...`, `Received from <name>/` |
| Old name rename | `music_move.rs` (`~/Music/Backspn` → `~/Music/Fades`) | at start |
| The four folder buttons | `prefs/pages.rs` `choose_folder` (stems l.862, sample sets l.590, recordings l.1006) | Library › File Management, Sampler, General |

Read from the code, not checked on a device: on iOS `dirs::music()` is `<data>/Music`, and
`<data>` is `Library/Application Support/Fades`, which the Files app does not show. The comment
on `dirs::recordings()` says Files shows it; one of the two is wrong. **Decided:** recordings,
sets and samples on iOS go under the root (`<Root>/Recordings`, …), and every iOS root is a
place Files shows (section 4). The move (section 3) takes the files from `<data>/Music` too.

Models and the test today: `device_test/performance/catalog.rs` (stem models, SHA-256),
`model_bundle.rs` (one download for all hosted models), `beat_model.rs` (asked on first use).
`app/performance.rs::update_performance` opens Preferences on Performance once
(`due(offered, tested, calm)`, `Store::offered` in `crates/capability/src/store.rs`); nothing
downloads or runs without a tap. `app/auto_performance.rs` is the scripted run
(`FADES_RUN_PERFORMANCE`), which keeps working.

## 1. The layout

One folder, the **root**, holds everything Fades writes for the User. Folders the User added
himself (a collection's folder, a dragged-in file, another app's library) are never written to
and never moved.

```
<Root>/
  <Collection>/<Artist>/<Album>/<NN Title>.ext   music of a collection (made here or received)
  Received/<Sender>/<Artist>/<Album>/<NN Title>.ext   someone else's music, no collection picked
  Imported/<picked folder name>/...                iOS copies of picked folders, their own tree
  Recordings/<prefix> <date>.wav
  Sets/<name>.fset                                  recorded sets (no longer inside Recordings)
  Samples/  Sample Sets/
  Stems/<hash file names as today>                  computers only; machine names, not browsed
  .staging/                                         hidden: received files until whole (section 5)
```

Stays in the data folder (not the User's music, rebuilt or cached): settings, library, models,
covers, waveforms, stem cache, logs, bookmarks, backups' default place stays as is.

**Names** (one pure function, `storage::layout::track_place(tags, ext) -> Vec<String>`):
- Artist: album artist, else artist, else "Unknown Artist". Album: album, else "Singles".
- File: `NN Title` with a two-digit track number when known (`D-NN` when disc > 1), else the
  title, else the file's own stem. The extension it has.
- Each part through `fades_library::received::rules::clean_part` (no separators, no characters
  any system refuses, NFC, no leading dot, Windows device names, ≤ 80 chars). The whole place
  ≤ `MAX_PLACE_BYTES` (200) under the root: the album, then the artist, are cut first.
- **Taken name:** same content (size + `storage::file_hash`) → it is that file already; other
  content → ` (2)`, ` (3)`. Names compare without case and in NFC (macOS, Windows and iOS
  file systems treat `Abc` and `abc` as one).
- Collection folder: `clean_part(name)`, given once and kept with the collection
  (`Collection::home`). Two names that make the same folder name get ` (2)`, as does one a folder
  of Fades' own or somebody's folder there has. A rename of the collection moves nothing.

## 2. Data model (settings)

```
storage_root: Option<PathBuf>        // None: not chosen yet (the setup asks)
storage_root_kind: RootKind          // InFades | DeviceMusic | Custom (iOS); Default | Custom (computers)
storage_before: Vec<(PathBuf, RootKind)>   // the roots chosen before: an undo goes back to the last
storage_move: MoveState              // Never | Offered | Running(log) | Waiting(log) | Stopped(log) | Done(log) | Undoing(log) | Declined
setup: SetupState { seen: u32, done: BTreeSet<Step> }   // Step = Root | Models | Test
```

- `Collection::receive` stays and keeps its meaning: `None` = the default,
  `<Root>/<Collection>`; `Some(folder)` = the User chose one of the collection's own folders or
  another folder in "Received music goes to ▸" (section 5a). A saved mark that is a folder
  Fades made (inside the old default root) is cleared by the move, so it follows the root.
- `recordings_dir`, `samples_dir`, `sets_dir`, `stems_dir`,
  `foreign_stems_dir` stay readable (tolerant persistence, no alias removed). They are only
  read to plan the move (section 3); once the root is set, `storage::layout` gives every path
  (`layout.recordings()`, `layout.sets()`, …) and the four "Choose…" buttons go.
  `stems_beside_track` stays: it writes beside the User's own track, by his choice.
- `storage_root` is this device's own: added to the device-only fields of
  `prefs/backup/restore.rs` (beside `recordings_dir`) so a restored backup never takes it.
- iOS: `InFades` and `DeviceMusic`/`Custom` paths go through `dirs::rebase_container` like
  every saved path; `Custom` and `DeviceMusic` keep a bookmark through the existing
  `native_dialog/ios/picker.rs` (`restore_access` at launch, before anything is written).
- Old `Store::offered` keeps its meaning for older builds; the setup writes it too.

## 3. Moving what exists (offered once, on an iPhone or iPad)

**On a computer nothing moves** (the User, 2026-12-16): the folder chosen is for what comes from
then on. What is in the earlier folders is used from there: sets are listed, stems are found. A
collection that gets another name keeps its folder.

**What is Fades' own** (moved): files under `dirs::music()`, `dirs::earlier_music()`,
`destination::default_root()` folders that Fades made for collections, `storage::imports_dir()`,
the earlier received folders that `received/moving.rs` knows, and the four saved folders when
they still hold their defaults. A collection folder the User added is not, even when received
music went into it; music received there keeps going there while the collection's mark says so.
Moved music is renamed to `<Collection>/<Artist>/<Album>/<NN Title>` (answered).

**Flow** (the `received/moving.rs` machinery, made general: `storage/move_plan.rs` pure,
`storage/mover.rs` worker):
1. **Check** (changes nothing): a plan of `(from, to)` per file, counts, bytes, room on the
   root's volume, the names that will get `(2)`. Shown in the setup's root step for an existing
   user, and in Library › File Management afterwards.
2. **Before the first move:** the library's safety copy (`importer::write_backup`, as
   `moving.rs` does) and a copy of the settings file.
3. **Each move is written to the log before it is made**, then made: `rename` on the same
   volume; across volumes copy, compare size and hash, then remove the source. The library row
   is repointed in the same step (`placer.rs` way). A stop at any point resumes from the log at
   the next start.
4. **Missing file:** skipped, its row untouched, listed as "not found" at the end. Nothing is
   deleted. **A file a deck has loaded:** left, moved at the next start. **Fades Sync:** its
   sweep pauses while the move runs.
5. **Side files** with the same stem and our extensions (`.fstem`, `.fades`) move with the
   track. Old folders are removed only when empty and Fades-made.
6. Collections' folder lists: the old Fades-made folder is replaced by `<Root>/<Collection>`.
7. **Undo:** the log replayed backwards (as today's "Undo" in `received_move.rs`), offered until
   the next move or a week.

Changing the root later (Preferences, the setup again) uses the same plan, old root to new.

## 4. iPhone and iPad: what is possible

The app may write only in its own container, plus folders the User picked in Files (kept with
a security-scoped bookmark). `UIFileSharingEnabled` and `LSSupportsOpeningDocumentsInPlace` are
already set (`scripts/ios-bundle.sh`), so `<container>/Documents` shows as On My iPhone › Fades.

| Choice | Path | Pick needed | Deleted with the app |
|---|---|---|---|
| **In Fades** (default) | `<container>/Documents` | no | yes |
| **Music on my iPhone** | a `Music` folder at the top of On My iPhone | yes, once | no |
| **Custom** | any folder in Files (On My iPhone, a USB drive, a cloud drive) | yes | no |

"Music on my iPhone": the app cannot create or even find the top of On My iPhone itself (it is
another app's storage, its path is not given to apps). So this choice opens the Files picker
with a line above it: "Tap On My iPhone, then Music (or New Folder › Music), then Open." It is
then kept like Custom, labelled as such (the User's choice, answered). Whether the folder picker
offers "New Folder" there is not verified; check on the iPad first (if not, the instruction
says to make the folder in Files beforehand).
A lost bookmark (folder deleted or renamed in Files): Fades says so and asks again; it never
writes elsewhere quietly. Cloud folders may hold files not downloaded: allowed, with a note.

Computers: **Default** `~/Music/Fades` (Windows: `<Music>\Fades`, Linux `~/Music/Fades`), or
**Custom** (any folder, external drives included). A custom root on an unplugged drive: things
that need it wait (received music already waits in staging) and REC says the folder is away;
nothing is written anywhere else.

## 5. Fades Sync's received filing (interface only)

The sharing rewrite calls one function and stops deciding folders itself:

```rust
// storage::layout
pub fn received_target(&self, to: Receiver<'_>, tags: &TrackTags, ext: &str) -> PathBuf
pub enum Receiver<'a> { Collection(&'a Collection), Person { sender_folder: &'a str } }
pub fn staging(&self) -> PathBuf   // <Root>/.staging: same volume, so placing is a rename
pub fn left(&self, c: &Collection) -> PathBuf   // "Left <Collection>" (removed from a shared collection)
```

For a collection it gives `<its receive folder or <Root>/<Collection>>/<Artist>/<Album>/<NN Title>`.
It replaces `destination::{destination, default_folder, default_root}` and
`sweep::Job::default_root`; `rules::sender_folder` stays (for `Received/<Sender>`).
The sender's own place (`rules::place_of`, `safe_place`) is no longer used for the folder
under the collection: the receiver names by tags. If the sync agent keeps staging in the data
folder, only `staging()` is dropped.

## 5a. "Received music goes to ▸" (the collection's menu in the left pane)

Kept, as the one per-collection choice. Today `browser/collections_menu.rs::receive_menu` lists
the collection's folders, then everything `folder_choices::choices` makes from
`places_here`: the default, `~/Music/<name>`, **every other collection's first folder joined
with this name** (`Music/Tracks/MP3`, `Music/MP3/MP3`, …), and **`<volume>/Music/<name>` on every
volume** (`drives()` lists all of `/Volumes`, hidden `.timemachine` and other apps' drives
included). That is where the made-up paths come from.

New list, in this order, each path once:
1. **`<Root>/<Collection>`**, marked "(default)" — the `None` mark.
2. **The collection's own folders** the User added (`Collection::folders`), as they are.
3. **Other folder…** (the system picker; on iOS kept by bookmark), the folder picked itself,
   not a made-up child of it. A folder picked before for this collection stays listed.

`folder_choices::choices` shrinks to that pure rule (`Places` keeps `root` and the
collection's folders; `Kind::Music`, `Kind::Collection`, `Kind::Drive`, `Kind::Picked` and
`drives()` go). Its two tests are rewritten: no path outside the root, the own folders and the
picks; a hidden volume never appears. The same list serves the other callers
(`app/received_asks.rs`, `app/wifi_popups.rs`, a collection another device shares).

## 6. The setup (full screen, not Preferences)

A view of its own (`setup/`), drawn instead of the hub while it is open: toolkit only, `Theme`
colours, no `egui::Window`, no Popup. Steps: **Storage → Models → Performance → Done.** Back and
Skip on every step; Skip leaves the step for later (Storage skipped = the default root).

```
Mac (window)                                         iPhone (full screen)
+------------------------------------------------+   +---------------------------+
| Set up Fades                        1 of 3  o-- |   | Set up Fades     1 of 3   |
|                                                |   |                           |
|  Where Fades keeps your music                  |   | Where Fades keeps music   |
|  Recordings, sets, stems, received music.      |   |                           |
|  Folders you add yourself stay where they are. |   | (o) In Fades              |
|                                                |   |     On My iPhone › Fades  |
|  (o) Music folder   ~/Music/Fades   812 GB free|   | ( ) Music on my iPhone    |
|  ( ) Other folder…  [Choose…]                  |   | ( ) Other folder…         |
|                                                |   |                           |
|  Existing files: 1,204 tracks, 38 GB can move  |   | 214 files can move here   |
|  [x] Move them here (a backup is made first)   |   | [x] Move them             |
|                                                |   |                           |
|                          [Skip]   [Continue]   |   | [Skip]        [Continue]  |
+------------------------------------------------+   +---------------------------+

| Models                              2 of 3 oo- |   | Performance      3 of 3   |
|  Stems, best        171 MB   [x]               |   | Tests what this iPhone    |
|  Stems, fast         78 MB   [x]               |   | can play: decks, stems.   |
|  Beats               12 MB   [x]               |   | About 2 minutes.          |
|  Checked after download. 261 MB in all.        |   | ### progress rows ###     |
|                          [Skip]   [Download]   |   | [Skip]          [Test]    |
```
(Sizes above are placeholders; the real ones come from `catalog::rows()`.)

- **Models** shows `catalog::rows()` plus the beat model, each ticked, one Download (the
  existing `Downloads`/`Fetcher`) for the ticked ones, progress per row; an unticked row is
  skipped (`performance_skip`) (answered). A skipped beat
  model is still asked on first use (`beat_model.rs` unchanged).
- **Performance** shows the same rows as the Performance page (`device_test/performance/ui.rs`
  drawn in the setup), started by its Test button (`performance_test`). When the test may not
  start (`device_test::may_start`: no output), the step says why and offers Skip.
- **Done**: one line per step (chosen, downloaded, tested or skipped), "Open Fades".
- **Re-run:** General page, a "Run setup again" button: all steps, current choices preset.
- **New user:** every step. **Existing user** (a settings file exists): the setup once, with
  Storage always (it is new) and the move; Models only when none is installed; Performance
  only when `tested` is none. `SetupState::seen` = the setup version, so a later new step is
  shown alone.
- `performance::due` and the first-launch `open_section(Performance)` are removed.

## 7. Code replaced

| Removed or emptied | By |
|---|---|
| `received/destination.rs` (default root, default folder) | `storage/layout.rs` |
| `folder_choices.rs` drives, music, other collections' folders | the short list of 5a |
| `dirs::music()/recordings()` as defaults, `stems::default_dir`, `storage::imports_dir` | `layout` |
| `prefs/pages.rs` folder buttons (stems, sample sets, recordings) | one "Storage" line + Change… |
| `prefs/received_move.rs`, `received/moving.rs` (one-time move) | `storage/move_plan.rs`, `mover.rs` (same log, undo) |
| `app/performance.rs::due` + first-launch open | `setup/` |
| `app/received_asks.rs`, `wifi_popups.rs` folder lists | the list of 5a |

`music_move.rs` (Backspn rename) stays, before the setup. **Size:** about 1,600 new lines
(~900 of tests; layout 450, move 650, setup 650, wiring 250), about 600 removed.

## 8. Tests (no network; fake `Fetcher` as `app/performance.rs` tests do)

- Pure: `track_place` (missing tags, disc/track numbers, reserved names, NFC/NFD, case, 200-byte
  cut, `(2)`), `received_target` per receiver, move plan from settings fixtures (what is
  Fades' own, what is not), the log: resume after a stop at each step, undo, missing file,
  loaded file, cross-volume copy (temp dirs as in `storage.rs` tests). Setup steps for new,
  existing, re-run. Old settings files read field by field (`storage_root` absent → `None`).
- `App::offline()`: first launch shows the setup, not Preferences; an existing tested user sees
  Storage only; the General button opens it; finishing Storage sets the root; Download with a
  fake fetcher fills the rows; Test with no output says why; recordings and `sets_dir()` follow
  the root.

## 9. Risks

- Big cross-drive moves are slow and can be cut (log, resume). A wrong "is it Fades' own"
  would move a User's folder: strict rule, every folder listed before, undo.
- iOS: lost bookmarks, cloud placeholders, access kept for the whole run. Windows: deep custom
  roots (parts cut, warned past ~50 chars). The sync rewrite shares only section 5's functions.

## 10. Questions (all answered by the User, 2026-12-16)

1. Own folders: the per-collection "Received music goes to ▸" menu decides; default
   `<Root>/<Collection>`; its list made sensible (5a).
2. "Music on my iPhone": picked in Files with an instruction, kept by bookmark (4).
3. Moved files are renamed to Artist/Album/NN Title (3).
4. Existing users: the setup once with only the new steps; Models: one Download, untick to
   skip (6).

## 11. As built

- **No folder chosen: every path is as before** (`storage::folders`). With one, the four folders,
  received music and the iOS imports are the layout's. The four "Choose…" buttons are gone; the
  pages show the folder in use. The saved fields stay and are read.
- **The folder is not there** (a drive unplugged, iOS access lost): Fades says so once, and again
  when something would be written. Nothing is written, there or anywhere else: no recording, set,
  sample or import starts, stems are not made, received music waits in the data folder. Only
  Fades' own place ("In Fades") is made again when it is missing, for it is on the device itself.
- **Modules.** `move_check` looks, `move_plan` decides, `move_folders` follows the collections,
  `move_begin` copies and writes the log, `mover` and `carry` move, `move_run` has the workers,
  `app/storage_move.rs` starts and ends it, `setup/move_view.rs` is its page.
- **One step** is a track with its side files (`.fstem`, `.fades`, `.ftracks` and their earlier
  names) and its row: all of it goes, or none. On one disk the file gets its second name, the row
  follows, the first name goes, so a file there already is never replaced. To another disk: a
  hidden copy, on the disk, compared byte by byte (no hash needed), then named. Finder tags and
  other extended attributes do not go along to another disk.
- **While files move** the old and the new folder are both the collection's, so a track is in the
  same collections at every moment. A track that would change its collections by moving stays, and
  is listed. The old folder leaves the list once nothing is left in it.
- **Sharing** rests from before the first file until the settings say it is over, and the app's
  look for new files at the start waits too. After a crash the next start ends the move first.
  What sharing remembers (`syncdata::leaving`: members, kept files) is told the new places at the
  end of every run, before sharing goes on.
- **On a computer** `Places::stay` makes the plan empty, so no move is offered or begun.
  `folders::all_sets` and `folders::earlier_stems` name the folders looked in beside the new ones.
- **A folder a person added inside a folder of Fades' own** stays, as every folder they added.
- **Undo** for a week, until the next move, or while another root is not chosen; not while a deck
  has a track. Names taken meanwhile get ` (2)`. The log and the copies (library, settings) are in
  `<data>/music-move`, and go at the next move.
- **Staging** stays in the data folder, where the sharing keeps it, not in `<Root>/.staging`.
- **"Received music goes to ▸"** has the list of 5a once a root is chosen, the earlier one before.
- **At full size:** `storage/move_rehearsal.rs` makes a move of a made-up library, or of a copy of
  a real one with small files standing in for the music. It kills the move again and again, then
  compares every file, row and collection, and undoes it.
