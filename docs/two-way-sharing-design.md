# Two-way sharing between own devices: design

Status: answered by the User and built, 2026-12-16 (section 8 holds the answers). Replaces the
"the sender decides" model of
2026-12-15 (`syncdata/src/given.rs`, `app/src/sync_host/given.rs`, `prefs/fades_sync_share.rs`).

## 0. What is wrong today

- Each card holds "Share with <device>": what THIS device sends. The iPad's ~300 MB of ticks
  meant "the iPad sends this"; the Mac's card for mopad says Everything, so the Mac offers 22 GB
  and the iPad refuses all of it (`sync_host/audio.rs::fits`, all or nothing per sender).
- Two lists per pair (one on each device), each saying only one direction.
- Status lines disagree (section 4).

## 1. Data model

**One shared list per pair of devices.** Both cards (Mac's card for mopad, mopad's card for the
Mac) show the same list; a tick on either side is a tick for the pair.

**Item identity** (already exists, no new ids needed):

| Item | Id | Source |
|---|---|---|
| Collection | `c:<uuid>` | `Collection::id` (`collections.rs`, `new_id`) |
| Playlist, smart list | `l:<sync key>` | list uuid (`CatalogList::key`, rule 7 in `fades-sync-data.md`) |
| Folder | `l:<sync key>` | key made once from its place; ticking a folder shares its subtree (`Catalog::resolve`) |

A smart list travels as its rules (records group `info`), and each side also sends the tracks
its rules match there; each device evaluates the rules on its own library.

**Pair state = a set of last-writer-wins registers**, one per item, plus one per settings kind:

```
Pair { items: { "<item id>": Entry }, kinds: { mappings, kits, prefs: Entry }, answers: { "<item id>": Answered } }
Entry { on: bool, at: Clock }      // Clock = syncdata::clock::Clock (wall ms, counter, device)
```

- **Where it lives.** Locally in `SyncDevice::pair` (settings, replaces `SyncDevice::shared`
  and `Collection::shared_with`). Published in the small summary `fades-catalog/<own dir>.json`
  (`scope_file::Summary`, new field `pairs: { "<other device dir>": Pair }`), NOT in
  `catalog.json`: the catalog folder is the only one that travels before anything is shared
  (`shares::configs`), and both sides must see the ticks before anything flows.
- **No two writers to one file** stays true: each device writes only its own summary.
- **How a tick becomes the pair's state.** A tick writes `Entry { on, at: next }` where `next`
  is past every clock seen for that pair (own and the other's). When a device reads the other's
  summary (each round, and on arrival of the catalog folder), it folds in every entry with a
  larger clock (`pair::merged(own, theirs)`, pure). The merge is commutative, idempotent and
  needs no order, so both sides converge to the same Pair after one exchange each way.
- **Concurrent tick/untick** on both sides: the larger clock wins (wall, then counter, then
  device id: never equal). The loser's card flips within one round; nothing was deleted, so a
  lost untick only means the list goes on being shared.
- There is no "Everything": only ticked collections and playlists are ever shared (answer 1).

## 2. Following both ways, and the audio

**Records.** Each side's import filter for the other becomes `Filter::Parts` resolved from the
Pair, the same for both directions. Today `scope_file::agreed`
→ `given::taken` builds it from what the SENDER gives; it is replaced by `pair::scope(pair)`,
resolved against the other's `catalog.json` as now (`scope_file::resolve`). Because both
filters hold the same lists, the existing record merge does the rest, both ways:
entries added/removed/reordered (fractional index, rule 6), rename (group `info`, last writer
wins), notes, comments. A list ticked while only one side has it is created on the other by
the import (as today for a picked list). No new conflict rule: concurrent edits of one shared
list are the record layer's per-field-group last-writer-wins.

**Playlists of a shared collection (the User, 2026-12-19).** A ticked collection brings every
playlist that holds a track of it, with the folders above it, both ways. Such a playlist brings no
audio of its own: its tracks outside the collection stay where they are, and the entries keep their
place on the other device's records. Each device says in its catalog which collections bring a
playlist (`CatalogList::brought_by`, tracks received from the other device included). A list
unticked by hand, or in a folder unticked by hand, stays out (`Parts::without`). Smart lists have
their own tick. Unticking the collection deletes nothing.

**Collections.** Membership is files in the collection's folders, not records. Both sides
already match a collection by id (`Collections::adopted`, `sharing::shared_by`, newest name
wins `with_names_followed`). With the collection in the Pair, each side's scope holds its id,
so each sends its members and the receiver's sweep files them into its own folder of that
collection (`received/sweep.rs::Known::destination`, by sender catalog id). Adding follows both
ways. A track removed from a shared collection on one side leaves it on the other too (answer 3):
its file there goes to the trash, or stays in "Kept from <collection>" beside the collection's
folder while something there still uses it (section 10).

**Audio.** Send map (`shares::plan`, `audio.rs`): tracks of the Pair's items that the other
says it takes, as today but from the Pair instead of `given::offered`. Receive side unchanged:
`audio::fits` per sender, nothing received until it fits, the existing message. New: the
receiver publishes its wait in its summary (`waiting: { "<sender dir>": { need, free } }`) so
the sender's card says it too ("Not enough space on mopad: needs 22 GB, 4 GB free").
**"Taken there" counts** stay (`device_shares::Taken`, from the other's published takes); a
line shows per item "here 120/130 · mopad 40/130".

Nothing is deleted from disk for good: what goes, goes to the trash (tombstones touch rows only;
Remove with audio stays only inside a receive folder and is not offered by this page).

## 3. Name conflicts

**Detection** (pure, `pair::conflicts(own_summary, their_summary, pair)`), for each item ON in
the Pair that the other side lacks by id:
- collection: the other has a collection with a different id and the same name (trimmed,
  case-insensitive);
- list: the other has a list of the same family (folder vs non-folder) with the same name
  under a parent of the same name path (lists in different folders may share names today).

**Until answered** the item is held: in the Pair as `on`, but left out of both scopes, and the
card line says "Needs your answer".

**The ask** (a `toolkit::Popup`, shown on both devices; the first answer wins and is written as
a Pair entry `resolve: { item, answer, at }`, so the other side closes its question):

```
"Ingrid" is on both this Mac and mopad, but they are two different lists.
  [Merge into one list]   [Rename the one here]   [Later]
```

**Merge.** One id from then on: the smaller id text survives (deterministic, whoever answers).
- Lists: the loser's tracks not already in the survivor are appended after the survivor's, in
  the loser's order; the loser is removed as a list (a row tombstone, never a file) with
  `merged_into: <survivor>` so a third device holding it merges the same way instead of
  losing it. Name: the survivor's.
- Collections: the loser's id is changed to the survivor's on its device
  (`Collections::with_id_changed`, new); its folders stay, so members are the union. A
  `merged: { loser → survivor }` alias in the summary lets third devices follow.

**Rename.** The answering device types a new name for its own item (the usual name check);
the conflict is gone and sharing starts.

## 4. Status line: both devices say the same thing

**Cause found in code (not measured on the devices):**
- The card's `chosen` is `SyncSettings::flowing()` (`prefs/fades_sync_devices.rs:55`) =
  the old global Music choice is set and Sync is not off. It is the same for every device, a
  leftover of the one-global-choice model. A device on which that choice was never made since
  the per-device cards (or Sync is off) prints "Not syncing." for every card
  (`texts.rs::device_line`, `!chosen`), though its catalog folder connects.
- The Mac lists the iPhone as active (`takes_part`) and offers `fades-library` to it; the
  iPhone, not flowing, does not share it back (`shares::configs`). The Mac never gets
  `UpToDate` for that folder from it (`peers.rs::sync_event`), so its line stays
  "Connected, syncing…" (`texts.rs` `(_, false, _)`). Also `syncing` is `view.working()`,
  a round with ANY device, not with this one.

**New rule** (pure, `texts::pair_line(PairFacts)`), each fact known to both sides through the
summaries, so both compute the same word:

| State | When |
|---|---|
| Sync off on <device> / here | either side's Sync switch off (published in its summary) |
| Paused | either side paused the other (published) |
| Nothing shared yet | Pair empty, no kind on, not `everything` |
| Needs your answer | a name conflict waits |
| Not enough space on <device> | the receiver's published `waiting` |
| Last seen <ago> | not connected |
| Syncing… | connected and (library folder not up to date with THIS peer, or audio of this pair moving either way: `overall::Transfer` of this device) |
| Up to date, <ago> | otherwise |

`SyncSettings::music`/`chosen()` stop gating anything; switching Sync on is the only switch.

## 5. Migration and mixed versions

**Every pair starts empty** (answer 2): nothing is seeded from yesterday's ticks. The old fields
(`shared`, `shared_with`) stay readable and are no longer written nor used; no `serde(alias)`
is removed. The person ticks again what the pair shares.

**Mixed versions.** A summary without `pairs` is an earlier version.
- Yesterday's version (writes `gives`): this side writes `gives` for it computed from the Pair,
  so it receives the pair's items; we take what its `gives` says (old rule, kept in a small
  `pair::older`). Its card shows the existing "Update Fades on <device>" line.
- Older still (no `gives`): as today (`Said::Older`, the choice made here before).
- Kinds with an older peer: as today (`kinds_from`).

## 6. UI: the card's one block

```
┌ mopad · Local network · Up to date, 2 min ago            [pause] [rename] [x] ┐
│ Shared with mopad                                                             │
│   Settings   [x] Controller mappings   [x] Kits   [ ] Preferences             │
│   [x] Ingrid            collection   52 tracks · 310 MB   here 52 · mopad 40  │
│   [ ] Collection        collection   9 812 tracks · 22 GB                     │
│   [x] Warmup            playlist     18 tracks · 120 MB   here 18 · mopad 18  │
│   [!] Ingrid            playlist     Needs your answer  [Merge] [Rename]      │
│   ▸ Gigs (folder)                                                             │
│   Up to 430 MB both ways                                                      │
└───────────────────────────────────────────────────────────────────────────────┘
```

- Lists both libraries' collections and lists in one tree (own summary merged with the
  other's, `Summary::merged`), each once by id; an item only the other has is marked
  "on mopad"; settings ticks above music (as now, cb8a046).
- The heading is "Shared with <device>" on both sides; no "Share with" / "shares with you" pair.

## 7. What changes, size, tests, risks

**Removed / replaced:** `syncdata/src/given.rs` (316 → kept small for older peers, ~80),
`app/src/sync_host/given.rs` (456, replaced), `Shared`/`MusicKind`, `Collection::shared_with`
writing, `sharing::taken_shares`/`with_shares` (folded into the Pair scope),
`given::chosen_there`, `SyncSettings::chosen()` gating, `texts::device_line`'s `chosen`.
**New:** `syncdata/src/pair.rs` (registers, merge, scope, conflicts; ~300),
`app/src/sync_host/pair.rs` (seeding, summary in/out, merge/rename actions; ~300),
`prefs/fades_sync_share.rs` rewrite (~300), `texts::pair_line` (~80),
`Collections::with_id_changed` (~30), list merge in `syncdata` (`project_lists`, ~120).
Rough total: ~14 files, +1 600 / −1 100 lines, plus ~700 lines of tests.

**Tests** (pure functions next to their code; wiring with `App::offline()` in
`crates/app/src/app/tests.rs`; loopback hosts on 127.0.0.1 only, nothing outside 127.x):
- `pair::merged`: commutative, idempotent, concurrent tick/untick → larger clock.
- `pair::conflicts`: same name other id per kind; same name different folder = no conflict.
- Merge: list order and dedupe, `merged_into` on a third device, collection id change keeps
  folders; rename clears the conflict.
- Two hosts on 127.0.0.1: tick on A, B shows it ticked and receives; edit on B (add, remove,
  rename) arrives on A; untick deletes nothing; space short → nothing received, both cards say
  "Not enough space on B"; both `pair_line`s equal in every state of the table.
- Migration: yesterday's settings (the person's state: Mac Everything for mopad, iPad ticks
  300 MB) read, and the pair starts empty.

**Risks:** a wrong wall clock on one device wins every tick race (HLC moves past seen clocks,
but not past a clock far in the future); merges are not undoable except by the library backup;
a third device seeing a merge before its pair does; first-scan hashing when a big list is
ticked; a track that leaves a shared collection goes to the trash on the other device
(put back from there, it is back on both).

The ghost "Collection" on the iPad (found on 12-16): tracks that arrived by sync counted as loose
tracks of the device's own first collection once a take shrank, and were then published as its
own. Fixed with this work (section 9).

## 8. The User's answers (2026-12-16)

1. **"Everything" is dropped**: only ticked collections and playlists are ever shared.
2. **Every pair starts empty**: yesterday's per-device ticks and older choices are read, never
   carried over as shares.
3. **A track removed from a shared collection on one device leaves it on the other too**: its
   file there goes to the trash. As with the names of a file on a disk, it stays for as long as one
   thing there points to it, a collection or a playlist (decided later the same day; before that it
   went to a "Left <collection>" folder, and those folders stay as they are, in no collection).
   Playlists follow removals both ways.
4. **Settings kinds**: one tick per pair per kind, both ways.
5. **Name conflicts**: both devices ask (Merge into one list / Rename the one here / Later); the
   first answer counts, the other's question disappears.

Kept: when what is shared does not fit on the receiver, nothing is received until it fits, with
the message (the sender's card says "Not enough space on <device>"). Unticking stops sharing;
nothing on disk is deleted. Both devices' cards show the same status for the pair (`pair_line`).

## 9. Fixes found on the iPad (12-16), part of this work

a. A track that arrived by sync (written first by another device) is never a loose track of the
   device's own first collection, and never a member of the collections it publishes. A stand-in
   (a row whose audio is not on this device) no longer covered by any share and never edited here
   leaves the library; **a track with its audio here always stays**, shared or not, in the
   collection whose folder holds it. Nothing goes while a pair's list is not known the same on
   both devices (not arrived, unreadable, an older Fades, a name conflict waiting).
b. A fresh install's empty default "Collection" stays out of the left pane while it holds nothing.
c. The catalog no longer passes on, as its own, tracks of devices no longer listed, and their
   files in the sync folders are no longer passed on either.
d. The folders `fades-catalog`, `fades-library` and `fades-settings` let through only the files
   Fades writes there (dot files, `.DS_Store`, caches and anything else are ignored).
e. The pair's settings ticks cannot loop: two hosts on 127.0.0.1 exchange settings a few rounds
   and settle.

## 10. Rules added while building

- **Tracks that left** (`syncdata/src/leaving.rs`, `app/src/sync_host/leaving.rs`): each device
  notes what a shared collection holds at each round and says what is gone as registers (`left` in
  the summary). Nothing is said on the first look, when a folder was taken off the collection,
  when the file is still where it was, or when the collection's folder is missing or cannot be read
  (a drive that is not connected). Moves are logged first, never replace a file, and wait for a
  loaded deck. A track deleted on one device never takes its row on the other with it: only `left`
  is followed.
- **Their files: kept or to the trash** (`app/src/sync_host/leaving/pointers.rs`, `to_trash.rs`).
  A file stays while something on that device points to it: another collection whose folder it is
  in (not one it left too), a playlist, a sample set, or what another device still brings there (it
  would come again at once). Histories say what was and drum kits hold copies, so neither counts.
  - *A shared playlist is a pointer like any other*, but its edits are taken in at the end of a
    round and the collections are looked at at its start. So a file that only playlists hold waits
    one more round (`waits`): taken off both on the other device, it goes to the trash.
  - *Kept*: moved to "Kept from <collection>", with its row, stems and companions. Where the move
    would take it out of another collection that holds it, it stays in its place and only counts as
    out of the shared one. Another app's files are never moved or put in the trash. Nor is a file
    whose track was taken out of the library only on that device.
  - *To the trash*: what the library holds is read, the intent is written (`left-trash.json`), the
    file goes on the round's thread, then its row, without a word to the other devices
    (`syncdata/src/let_go.rs`). If the trash does not take it nothing changes and the next round
    tries again. A file on a deck waits.
  - *A kept file whose last pointer goes* is put in the trash at the next round. Only files noted as
    kept (`Leaving::kept`: this track at this path): one that was moved, is another track's or was
    put back is the person's, and is forgotten. Taking any other track off a playlist deletes
    nothing.
  - *Put back* (or added again), it says "it is here" with a newer time: the device that removed it
    gets it back too, unless it still has the file elsewhere, which stays there.
  - A track in the trash is not fetched again from a device that does not know yet (`aside`).
- **Most of it gone at once asks** (the User, 2026-12-16; `Removal` in `syncdata/src/leaving.rs`,
  `app/src/sync_host/removals.rs`, `prefs/fades_sync_removal.rs`): more than 20 tracks and more than
  half of the collection. The device where they went asks, in a dialog (Enter does not answer it)
  and on the card of each device the collection is shared with; the other cards say "Waiting for
  your answer on <device>" (`asks` in the summary). Until the answer nothing is said, nothing is
  removed, and what went is not fetched again.
  - **Remove there too**: said as any removal (`left`).
  - **Keep them**: the rows come back here (a later "exists" than the deletion's,
    `syncdata/src/bring_back.rs`) and the tracks are named as wanted back (`wants` in the summary),
    so the other device offers them whoever added them; their audio is copied when it all fits. A
    track that is elsewhere on this device stays there and is not copied.
  - **Later**: nothing; the card keeps asking, the dialog comes back after a restart.

  The answer is written to `leaving-answers.json` at once and done by the next round, so it counts
  after a restart. It carries the time of the question: it answers that removal only. If some of the
  tracks come back meanwhile, the question is about the rest. Playlists are not part of it: deleting
  a track takes it off its playlists, and a shared playlist follows that at once, as any edit.
- **An edit goes out about 5 s after the last one** (`Edits` in `sync_host/schedule.rs`): it is noted
  once, not for as long as it waits, which put every edit off to the 60 s limit.
  An edit made while a round runs may be written down after that round's export; it counts as
  unsynced until it is exported (`db::unsynced`), and so makes the next round.
- **Merging two lists** (`syncdata/src/list_merge.rs`): the entries, comments and note of the one
  that goes are added to the one that stays. Two lists that cannot be one without losing something
  (a smart list and a playlist, other rules) both stay, one renamed. A copy of the library is kept
  first, where the platform keeps copies; without it nothing is merged.
- **The empty default collection** of a fresh install is not published; another device's
  collection of the same name takes its place when it is shared.
