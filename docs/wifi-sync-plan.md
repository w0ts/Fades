# Wi-Fi sync between the iPad and the desktop app: plan (stages 1 and 2)

Status: decided (2026-12-07, see Decisions at the end). Built so far: the track identity (`Library::track_uid`, `track_by_uid`; the `uid` column holds the file's byte hash, taken the first time it is asked for). Nothing else is built. Origin: item 54 of the Mobile section in `Fades-Plus/docs/TODO.md`.

## 1. What exists and can be reused

| Piece | Where | Use for sync |
|---|---|---|
| Network tempo sync | `crates/link` (UDP multicast `224.76.78.75:20808` plus v6, sockets by `socket2`, no mDNS, no TCP) | Not reusable for data: tempo packets only. Its multicast discovery is the wrong tool on iOS (needs the multicast entitlement); use Bonjour. |
| Library DB | `crates/library`, one SQLite file (`library.sqlite`), schema in `lib.rs`: `tracks` (path UNIQUE, id local integer, tags, bpm, grid anchor, key, rating, playcount, color, `overview` BLOB, `dirty`), `cues`, `transients`, `nodes` (playlist tree, `uuid`), `playlist_entries` (`track_id` + NML `key`), plus tables in sibling modules (`automatic_cues`, `track_measures`, `sound_vectors`, `history_*`, `sample_*`, `retag_*`, `plus_*`). | Source of truth for metadata. No stable cross-device track identity yet: `id` and `path` are per device. |
| Settings | `settings.json` (28 KB), `mappings.json` (208 KB, `.fmap`), `ui-state.ron`, `Kits/` (5 MB, `.fkit`), `secrets.json` + `secrets.key`, `FADES_SETTINGS/LIBRARY/MAPPINGS` env overrides | Tolerant per-field persistence already exists, so a field-level merge is natural. Secrets never sync. |
| Collections I/O | `crates/library/src/exchange.rs` (m3u, NML playlists import), `crates/formats` | Interop formats only; Fades must not write other apps' formats. Sync uses our own format. |
| Files onto the iPad | `crates/app/src/storage.rs` (`pick_and_copy`, copies a picked folder into the app's imports folder), `music_folders.rs` (folder state, rescans) | Audio arrives by copy from Files/USB; tracks keep an app-local path. |

Per device (never synced): track `path`, `music_folders`, audio devices and routing, window/layout and `ui-state.ron`, MIDI/controller selection, `secrets.*`, stem model and caches (`models`, `stem-cache`), `usb-waveforms`, `*.running`, logs. Shareable: tags, ratings, color, hot cues and cue names, grids (`bpm`, `grid_anchor_s`), keys, LUFS, overview, transients, automatic cues, playlists/folders/smart lists, history, sample sets, kits, mappings, the portable settings (theme off, features, prefs pages).

## 2. Sizes (read-only queries on a COPY of the Mac library, 2026-12-07)

The real library is much larger than the 659 tracks in the TODO note: **21,336 tracks, 247 MB file, 38,299 cues, about 156 GB of audio.**

| Group | Size | Note |
|---|---|---|
| `transients` (4,989 tracks analysed) | 102 MB | about 20 KB a track, biggest table |
| `sound_vectors` | 65 MB | similarity data, derived: rebuildable, do not sync |
| `tracks` rows (without overview) | about 25 MB (about 1.2 KB a row) | the core metadata |
| `overview` blobs | 14 MB (2.8 KB a track) | inside `tracks` |
| `track_measures` plus indexes | 36 MB | derived, rebuildable |
| `cues`, `automatic_cues`, section slots | about 4 MB | hot cues, user work: always sync |
| Settings plus mappings plus kits | about 5.3 MB | |
| Audio files | 156 GB | not a Wi-Fi sync job for the whole library |

Sync payload sizes: metadata plus cues plus playlists about 30 MB first time (gzip about 8 MB), a few KB for a day's changes. With transients/overview about 150 MB first time. Over local Wi-Fi (about 20 MB/s) that is seconds to under 10 s. Audio: about 7 MB a track, so a 60-track set is about 420 MB (about 20 s); the iPad's 4 GB RAM is no limit here, its storage is.

## 3. Transport, security, platform limits

- **Discovery:** Bonjour service `_fades-sync._tcp` (the Mac advertises, the iPad browses, or either way). Crate: `mdns-sd` (MIT/Apache-2.0, pure Rust, no unsafe in our code) on both; on iOS `mdns-sd` works over plain sockets but iOS only allows it with the local-network permission. Fallback: type the Mac's address shown on its Fades Sync page.
- **iOS Info.plist** (written by `scripts/ios-bundle.sh`): add `NSLocalNetworkUsageDescription` ("Fades finds your computer on the local network to sync your library.") and `NSBonjourServices` = `_fades-sync._tcp`. No multicast entitlement needed for Bonjour browsing; free developer signing is enough. The system prompt appears on first browse.
- **Protocol:** one TCP connection, TLS, small framed protocol (length-prefixed JSON for control, raw/gzip chunks for blobs and files). Plain HTTP+JSON is an alternative; framed TCP is simpler for two Fades endpoints and for resume.
- **TLS and pairing:** each device makes a self-signed key once (`rcgen`, MIT/Apache; `rustls` 0.23 with `ring`, Apache/MIT/ISC, all GPL-3 compatible; `rustls` and `ring` are already in `Cargo.lock`). Pairing: the Mac shows a 6-digit code; the iPad types it; a PAKE or a code-bound HMAC over both certificate fingerprints proves both sides saw the same code (`spake2` crate, MIT/Apache, or HMAC-SHA256 of the two fingerprints keyed with the code, retries limited to 3 per code). After that each device pins the other's certificate fingerprint; later syncs need no code. "Forget this device" deletes the pin.
- **Background:** iOS suspends sockets in the background, so sync runs only with the app in front (keep-awake exists in `crates/app/src/keep_awake`). Resume is by per-table cursors, so a cut connection costs nothing.
- **Rules from AGENTS.md:** LAN only, no cloud, no relay, no accounts, no telemetry (the app sends no usage statistics); nothing leaves the paired devices. Own formats only: the wire format is Fades' own (`.fsync` change sets, versioned, readable by older versions field by field), never another app's format. Library and settings files stay untouched until a sync finishes, then swap in one SQLite transaction; always a `Backup/` copy first (the folder exists).

## 4. Data model prerequisites (needed by every option except A)

- **Stable track identity:** add `uid` (a content hash of the file's first/last chunks plus size, or the existing analysis fingerprint if one exists) and map `uid` to the local `id` and `path`. Tracks match across devices by `uid`, not path.
- **Change tracking:** `updated_at` (hybrid logical clock, device id as tie break) per record or per field group, plus a `tombstones(table, uid, at)` table for deletes. One schema migration, tolerant on read.
- **Playlists:** `nodes.uuid` already exists; entries reference tracks by `uid`.

## 5. Options

| Option | What it does | Effort | Risks | User sees |
|---|---|---|---|---|
| A. Snapshot push or pull (Mac to iPad, or iPad to Mac, whole metadata replaced) | Pair, then the receiving side swaps in a metadata snapshot (tracks, cues, playlists, kits, settings subset), path mapped by `uid`/file name | about 8 days | One side's later edits are lost; the iPad's new cues overwritten; path mapping still needed | Sync page: Pair, "Pull from Mac", progress, done |
| B. Two-way record-level merge | A plus change tracking: last-writer-wins per field group (tags, rating, grid, cues as a set per track), set-union for playlists with tombstones | about 16 to 20 days | Clock skew (use HLC), merge bugs corrupt a 21k library (always backup, dry-run diff first), schema migration | Sync page with Sync now, status, last sync, "N changes each way", conflicts list |
| C. Audio by folder (Files app, SMB, or USB) plus metadata by A | Audio stays outside the app's protocol; metadata via A | A plus 1 day | The iPad can't reach SMB shares easily; no progress inside Fades | As A, plus a note on how to copy audio |
| D. A plus audio transfer for chosen playlists | Pull one playlist's audio over the same connection (resumable, hash-checked) | A plus about 5 days | Storage on the iPad, long transfers in the foreground | As A, plus "Send this set's audio to the iPad" |

## 6. Recommendation and stages

Recommend **B in stages, shipping A first**, with D after. The user's real need (new hot cues and sets made on one device show up on the other) is a merge, but a read-only pull proves pairing, discovery, the local-network permission and the schema cheaply.

| Stage | Content | Days | What the User can look at |
|---|---|---|---|
| 1 | Pairing (code, pinned TLS), Bonjour discovery, "Sync" page in Settings on both. The iPad pulls the Mac's library metadata read-only (tracks matched by file name and duration where `uid` is absent, cues, playlists) into a separate "Mac" source, nothing local overwritten | 6 to 8 | iPad: pair with the Mac, see the Mac's 21k tracks and playlists as a source, analysis and cues usable on tracks that have audio |
| 2 | `uid`, `updated_at`, tombstones migration; two-way merge of cues, ratings, tags, playlists; backup plus dry-run summary before applying | 8 to 10 | "Sync now" with a count of changes each way |
| 3 | Settings and mappings and kits (portable keys only, per-device keys skipped), per-item opt-in | 3 | Checkboxes: what to sync |
| 4 | Audio for chosen playlists, resumable, SHA-256 checked | 5 | "Send this set's audio" |

Tests: the merge and protocol are pure functions in `crates/library` and a new `crates/sync` (no UI types), tested with two in-memory databases; the pairing handshake and a loopback TLS round trip are unit tests. Nothing needs the iPad until stage 1 is tried by hand.

## 7. Questions that decide the build (for the User)

1. **Direction at the start:** Mac to iPad pull first (Recommended); two-way from day one; iPad to Mac first.
2. **What counts as shared:** cues, ratings, tags, playlists and sets only (Recommended); plus grids and analysis (adds about 120 MB first time, saves analysing on the iPad); plus settings and mappings.
3. **Audio:** metadata only, audio stays copied by hand (Recommended for stage 1); later, chosen playlists over Wi-Fi.
4. **Pairing:** 6-digit code shown on the Mac (Recommended); QR code scanned from the iPad's camera; no pairing on a trusted home network (not recommended).
5. **Track matching:** by a content hash computed once per track (Recommended, accurate but a first scan of 156 GB on the Mac is long, so only for tracks present on both); or by file name plus duration (fast, wrong for duplicates).

## 8. Risks

- The library is 32 times bigger than the TODO note assumes; merge and first transfer must stream, not load into memory.
- Hashing audio for identity is the slow part; compute lazily and cache in the `tracks` row.
- Local-network permission denied: show a clear message and the typed-address fallback.
- Two writers during a sync: lock the library for the sync, and refuse while a deck plays (sync is never to run during a set).
- A new `mdns-sd`, `rcgen`, `spake2` dependency set must pass `scripts/check.sh` and the GPL review; unsafe stays denied.


## Decisions (the User, 2026-12-07)

- Direction: Mac to iPad, read-only pull first.
- Shared: cues, ratings, tags, playlists.
- Audio: also, for the playlists the User picks to sync.
- Pairing: the iPad's camera reads a QR code shown on the Mac (the QR carries the Mac's address and the pairing secret; needs `NSCameraUsageDescription` on the iPad).
- Track matching: a content hash computed lazily, once per track (the User, 2026-12-07).

## Stage 1a built (2026-12-07): the sync library, no UI, no app wiring

Crate `crates/wifisync` (package `fades-wifisync`, GPL-3.0-or-later) and one module in the library, `crates/library/src/remote.rs`. New dependencies: `rcgen` 0.14 (ring, no aws-lc), `qrcode` 0.15 (no image features), `mdns-sd` 0.22; `rustls` 0.23 with the `ring` provider, TLS 1.3 only. Nothing is written to the app's data folders by the crate: the caller stores `Identity::to_json()` (a secret: private file) and `Pins::to_json()`.

### API

| Piece | What it gives |
|---|---|
| `Identity` | `generate()`, `fingerprint()` (SHA-256 of the certificate DER, `Fingerprint`, hex), `to_json` / `from_json` (key as PKCS#8 and certificate, base64) |
| `Pins` | Shared set of trusted fingerprints with a name: `add`, `forget` ("Forget this device"), `contains`, `list`, `to_json`, tolerant `from_json` |
| `PairingPayload` | `to_text()` / `parse()` (strict), `qr() -> QrMatrix { size, rows: Vec<Vec<bool>> }` (true = dark module; the UI draws a 4-module light border) |
| `Server` | `start(identity, pins, Arc<Mutex<Library>>, ServerOptions, StopFlag)`, `addr()`, `fingerprint()`, `offer_pairing(host) -> PairingPayload` (new single-use secret), `close_pairing()`, `shutdown()` (also on drop). Accept thread plus one thread per connection (at most 4), idle timeout 30 s |
| `Client` | `new(identity, pins, name, StopFlag)`, `pair(&PairingPayload) -> PairedDevice` (pins the desktop), `pull(&Peer, &mut Library, &PullOptions) -> PullReport`, `forget(&Fingerprint)`. `PullOptions { batch, retries, retry_delay, resume_incomplete }` |
| `discovery` | `Advertiser::start(name, host, port, fingerprint)` and `Browser::start()` / `next(timeout) -> Found` for `_fades-sync._tcp` (TXT: `fp` = first 16 hex digits, `v` = protocol version). Discovery only finds an address; pairing still needs the QR |
| `fades_library::remote` | Export: `Library::export_batch(Table, after, limit) -> ExportBatch { rows, next }` for `Table::{Tracks, Cues, Playlists, Entries}`; `tracks_missing_uid(after, limit)` and `uid_coverage()`. Import: `remote_begin(device, name, fresh)`, `remote_cursors`, `remote_import_batch`, `remote_finish`, `remote_forget`, `remote_devices`, `remote_complete`. Query: `remote_tracks(device, after_row, limit) -> Vec<RemoteListing { row, track, local_id }>` (`local_id` is the local track with the same uid), `remote_cues`, `remote_playlists`, `remote_playlist_uids`, `remote_match_counts` |

Identity and hashing: only tracks that already have a uid (`Library::track_uid`) are exported. A caller that wants the rest on the tablet works `tracks_missing_uid` off in the background (`track_uid(id)` hashes the file and stores the result), then pulls again. Nothing hashes by itself. A pull is always a full snapshot from cursor 0; a track hashed after the cursor passed it arrives on the next pull.

What travels: tracks (uid, title, artist, album, genre, label, comment, comment2, remixer, producer, mix, catalog no, release date, key text, musical key, bpm, grid anchor, grid map, duration, rating, colour, lufs, analysed flag); cues (by track uid, without the rebuilt beat-grid marker); folders and playlists (key = the list's uuid, or `n<id>` for a folder, plus the parent key); playlist entries by track uid. Never: the path, cover, overview, play count, last played, locked flag, a smart list's query (it is about the desktop's library; stage 1b sends its resolved members instead, see below), or anything per device.

Tablet tables (all keyed by the remote device id = the desktop's certificate fingerprint, hex): `remote_devices`, `remote_cursors`, `remote_tracks`, `remote_cues`, `remote_playlists`, `remote_entries`. Created and migrated tolerantly in `Library::init` (missing columns are added; unknown fields in a row are ignored; an unreadable row is skipped and counted). No local table is touched. A batch and its cursor are stored in one transaction.

### Pairing and trust

1. The desktop calls `offer_pairing(host)`: a random 256-bit secret, valid for 10 minutes, 3 wrong tries, single use. The QR text is `fades-sync://<host>:<port>/?s=<secret, base64url, no padding>&f=<desktop certificate fingerprint, 64 hex>` (IPv6 hosts in brackets; exactly these two keys).
2. The tablet connects over TLS 1.3 and accepts the desktop's certificate only when its fingerprint equals `f` (a man in the middle is refused before anything is sent). It presents its own certificate.
3. It sends `Pair { proof }` with `proof = hex(HMAC-SHA256(secret, client_fp || server_fp))` (raw 32-byte fingerprints). The desktop checks it in constant time (`Mac::verify_slice`); on success it pins the tablet's fingerprint and answers `PairOk`, and the tablet pins the desktop's. The secret never crosses the network and is never logged (`Debug` prints `Secret(..)`).
4. Later connections need no secret: the client verifier accepts only the pinned fingerprint (a changed certificate fails the handshake); the server accepts any client certificate at the TLS level (the handshake still proves the key) and then refuses, with an `unpaired` error, a fingerprint that is not pinned.

### Wire format

One TCP connection, TLS 1.3. Frame: `u32` big-endian length (kind byte plus payload), one kind byte, payload. Cap: 8 MiB per frame, and 8 MiB after gunzip; the length is checked before the payload is allocated.

| Kind | Payload |
|---|---|
| 0 | JSON message |
| 1 | JSON message, gzip (used for any message over 1 KiB) |
| 2 | raw blob (chunks for the later audio stage) |
| 3 | blob, gzip |

JSON messages carry `"t"`; every field has a default, unknown fields are ignored, an unknown `t` reads as `Unknown` and is answered with an `unsupported` error.

```
{"t":"hello","v":1,"min":1,"name":"..."}          both sides, first (client then server)
{"t":"pair","proof":"<hex>"}                       client, only to pair
{"t":"pair_ok"}
{"t":"pull","cursors":{"tracks":0,"cues":0,"playlists":0,"entries":0},"batch":300}
{"t":"batch","table":"tracks","rows":[{...}],"next":1234}
{"t":"done"}
{"t":"error","code":"unpaired|pairing|version|unsupported|protocol","message":"..."}
```

Version: each side states the version it speaks (`v`) and the oldest it reads (`min`); the connection uses the lower `v` and fails with `version` when the ranges do not meet. The server sends the tables in the order tracks, cues, playlists, entries, in batches of 300 rows (the client may ask 1 to 1000), each batch's `next` being that table's cursor (a row id of the desktop's table). A cut connection is resumed by the client: it reconnects (up to `retries`) and sends the cursors it stored, so nothing is sent twice. `resume_incomplete` does the same after the app was closed in the middle of a pull.

### Tests (`cargo test -p fades-wifisync`, 37 tests; `cargo test -p fades-library remote`, 6 tests)

Pairing: success with both pins; wrong secret; single use; three wrong tries close it even for the right secret; a QR with a wrong fingerprint is refused (TLS error). Trust: pinned reconnect without a secret; an unpinned device refused; forgetting on either side; a changed desktop certificate refused. Wire: round trips, gzip, blobs, oversize and at-the-limit frames, a gzip bomb, cut and junk frames, stalled reads and the stop flag, tolerant reading of older and newer messages, version negotiation. Data: a loopback pull of 3,000 tracks, 4,500 cues, 21 folders and playlists and 2,000 entries (about 0.3 s, 33 batches); a connection cut after 40 KB resumed without duplicates; an incomplete pull resumed later; nothing the desktop exports contains a path.

### Not done in stage 1a

No UI, no app wiring, no iOS Info.plist entries, no progress callback (the report comes at the end), no audio transfer, no two-way merge, no change tracking (every pull is a full snapshot), no real network test of the Bonjour part (only its pure pieces are tested).

## Stage 1b built (2026-12-07): the app on both ends

Code: `crates/app/src/wifi_sync/` (the manager and its workers), `crates/app/src/prefs/wifi.rs` (the Preferences section), `crates/app/src/browser/remote.rs` (the library's COMPUTERS source), `crates/app/src/app/wifi.rs` (the per-frame tick). The Info.plist keys are in `scripts/ios-bundle.sh`.

### What the User can do

- Mac: Preferences, Fades Sync page, Share this library. Turn the switch on (off by default: nothing listens until then), optionally set the name, press "Pair a device": a QR code, the pairing text (a 10-minute single-use code) and a countdown appear. "N of M tracks identified" shows the background work that gives every track its identity; it pauses while a deck plays. Paired devices are listed with Forget. A deck playing refuses a sync (the iPad says so).
- iPad: Library, left pane, "Sync with a computer…" (also Preferences, Fades Sync page). Type or paste the pairing text, press Pair: it pairs and pulls. The computer then appears under COMPUTERS in the library's left pane with its playlists. Later pulls: "Pull now" next to the computer (needs the Mac's switch on, same Wi-Fi). Progress per table and plain-words failures are shown; the screen stays awake during a pull.
- A computer's rows are read only. A row whose audio is on the iPad (same content hash) loads the iPad's own file, with the Mac's cues only when the iPad's track has no cues of its own; a row without local audio is greyed and does not load.

### How it works (decisions)

- Each worker (server, identity hasher, pull) opens its own `Library` connection to the library file (WAL), so the screen is never blocked; only tests share one in-memory library (`LibrarySource::Shared`).
- Identity and pins live in `wifi-sync.json` beside the settings file (`FADES_SETTINGS` is honoured), mode 0600, written through a temp file and a rename; never in the library or the settings export, never logged (`Debug` hides the key). The settings file holds only the switch and the name (`wifi_sync`, read field by field).
- Two pin sets: devices allowed to read this library, and computers this device trusts. The server re-checks the pin at every pull, so Forget works on an open connection.
- Gate: a deck playing refuses before a pull and between batches (`Error::Busy`, error code `busy`); the pull stops with a message and resumes later. The server runs only while the switch is on; the iPad build never serves.
- The identity worker also runs on a device that holds a computer's library, so its own tracks can match; the list is read again when more tracks match (at most once a second).
- Smart lists travel as resolved members: node kind `smartlist` plus the new table `smart_entries` (cursor `list_id * 1_000_000 + offset`, resumable inside a long list). This replaces "never: smart lists" in stage 1a.
- Progress callback: `PullOptions.progress` (`Progress { table, table_rows, total_rows, batches, attempt }`) after each stored batch. Existing tests changed in one respect: a client pull with a computer that is not pinned now returns `Error::Unpaired` instead of a generic error (three asserts updated).
- Bonjour browsing starts only while the sync section is on screen (so iPadOS asks for the local-network permission then, not at launch).
- The address in the QR is the computer's address on the route to the outside (a UDP socket is connected, nothing is sent).

### Tests

`cargo test -p fades-wifisync`: 41. `cargo test -p fades-library`: 323 passed. `cargo test -p fades-app wifi_sync`: 32 (27 in the module: manager end to end over loopback, off by default, switch on/off closes the port, playing refuses, Forget refuses later pulls, persistence round trip and file mode, old settings files, QR, rules, store, hasher; 5 whole-app tests with two apps in one process). Synthetic data only.

### Not done

- Camera scan: BUILT (2026-12-07, see "Camera scan" below), compile-checked only: never run against a camera.
- Not tried on a real iPad or a real network: Bonjour announcing and browsing, the iPadOS permission prompts, the camera scan, keep-awake during a real pull (wired, not observed).
- No two-way merge, no change tracking, no automatic pull (only "Pull now" and the pairing pull). Audio transfer: built, see "Stage 2: audio".
- The iOS compile check: `cargo check -p fades-app --target aarch64-apple-ios` needs rustup's cargo first in PATH (`PATH="$(dirname "$(rustup which cargo)"):$PATH"`); Homebrew's cannot find the iOS std. `aarch64-apple-ios-sim` does not build here (bindgen in `signalsmith-stretch` and `rubberband-sys` rejects the `-sim` triple). Clippy for the iOS target stops at dead-code errors in `crates/control` (other work), so the scan code was checked by the host clippy plus the iOS `cargo check`, with no warning from it.

### Trying it by hand

1. Mac: build and run the desktop app, Preferences, Fades Sync, Share this library: switch on, "Pair a device". Wait until "N of M tracks identified" is complete (tracks without an identity are not sent).
2. iPad (same Wi-Fi): open "Sync with a computer…", type the pairing text from the Mac or press Scan and point the camera at the QR code (see the camera trial below), Pair. Allow the local-network prompt.
3. COMPUTERS now lists the Mac. Open it: tracks and playlists; ones whose audio is on the iPad are normal, others greyed; load one and check the cues.
4. Start a deck on the Mac and press "Pull now" on the iPad: it must say a deck is playing. Stop the deck: it works. Forget the iPad on the Mac: the next pull must say the computer does not know this device.

### Camera scan (built 2026-12-07)

- Code: `crates/app/src/wifi_sync/scan.rs` (the `CodeScanner` trait, and a stub for builds without a scanner), `scan/machine.rs` (everything decidable, safe, with the tests: the permission from the system's status, the state machine idle / asking permission / scanning / denied / done, accepting only text that starts with `fades-sync://` (and is not absurdly long), ignoring other QR codes and repeated reads, the messages), `crates/app/src/native_dialog/ios/scanner.rs` (the only part that touches AVFoundation and UIKit, behind one documented module-level `#![allow(unsafe_code, ...)]`, as `picker.rs` does). Wired in `WifiSync::{start_scan, poll_scan, scanning, scan_unavailable}` and `prefs/wifi.rs` (`pair_box`).
- Not blocking: egui and UIKit share the main thread, so `start()` only asks (the permission prompt, or the scanner screen) and the screen calls `poll()` every frame (the section asks for a repaint while it runs). Whatever the camera side says goes through a mutex-guarded queue (`Inbox`).
- The scanner screen: a full-screen modal over the app's top view controller; the view's layer is an `AVCaptureVideoPreviewLayer`; a capture session with the default video device and an `AVCaptureMetadataOutput` for QR codes only; Cancel button and a hint. Reads arrive on the main queue; `startRunning` and `stopRunning` run on a serial queue of their own. The first text starting with `fades-sync://` stops the session, dismisses the screen and is handed to `pair_from_text`, the function the typed text uses, so `PairingPayload::parse` still does all the checking. Cancel, or the app going to the background, ends the scan with nothing delivered. The scanned text is never logged (only "a pairing code was read"); `Message`'s `Debug` hides it.
- The Scan button: enabled when a camera exists (and no pull or scan is running). No camera (the simulator) or a build without the scanner: greyed, with the reason on hover. Camera turned off in Settings (or restricted): pressing it says so, with the way to turn it on, and the typed path stays.
- Dependency: `objc2-av-foundation` 0.3.2 (Zlib OR Apache-2.0 OR MIT), iOS only, `default-features = false`, features `std`, `AVCaptureSession`, `AVCaptureDevice`, `AVCaptureInput`, `AVCaptureOutputBase`, `AVCaptureMetadataOutput`, `AVMetadataObject`, `AVCaptureVideoPreviewLayer`, `AVMediaFormat`, `objc2-quartz-core`, `objc2-core-foundation`, `block2`, `dispatch2`; plus `block2` 0.6 as a direct iOS dependency (the permission prompt's completion block). No other new crate: its dependencies were in `Cargo.lock` already.
- Not verified (needs the iPad): that the preview shows, that the QR is read, the iPadOS camera prompt and its wording, rotation of the preview and the Cancel button's place, dismissal while a pull runs, the background stop, the simulator's greyed button. Known rough edges: the Cancel button and the hint are at fixed positions (top left); the finished scanner's session object stays in memory until the next scan.

### Trying the camera scan by hand

1. Mac: Preferences, Fades Sync, Share this library: switch on, "Pair a device" (the QR code shows). iPad build installed; same Wi-Fi.
2. iPad: Library, "Sync with a computer…", press Scan. First time: the system asks for the camera; allow. A full-screen camera view opens with Cancel at the top left. Point it at the Mac's QR code: the view closes by itself and the pairing starts as with the typed text.
3. Other cases: press Cancel (back to the section, no message); scan a QR code of something else (nothing happens); turn the camera off for Fades in Settings and press Scan (a message names Settings); press Home while the camera view is up (it closes); on the simulator the Scan button is greyed and says there is no camera.

## Stage 2: audio (built 2026-12-07)

The audio of chosen playlists is pulled from the computer over the same paired connection and kept as the iPad's own copies. Code: `crates/wifisync/src/audio.rs` (shared pieces and the tablet's `Client::fetch_audio`), `server.rs` (`serve_file`), `crates/library/src/remote_audio.rs`, and in the app `wifi_sync/{audio,keep,fetch,space}.rs`, `prefs/wifi_audio.rs`. Not in this stage: two-way merge, automatic pull.

### What the User does

iPad (or any device that holds a computer's library): Preferences, Fades Sync, under a paired computer, "Keep on this device": tick one or more playlists (smart lists count: their resolved members). Each ticked playlist shows "N tracks to copy, SIZE; M here already". Press "Copy audio". Above 500 MB a question asks first. Cancel stops it and keeps what arrived; "Copy audio" again goes on from there. The choice is kept in the library (`remote_keep`), so it survives new pulls.

### Protocol (version 2; a version 1 computer is told so and nothing is sent)

```
{"t":"file","uid":"<identity>","offset":N}                       client: this track's audio from byte N
{"t":"file_info","uid":"..","size":S,"offset":N,"ext":"flac"}    server: whole size, where the blobs start
raw blob frames of at most 1 MiB each (never gzip: audio does not shrink)
{"t":"file_end","uid":"..","sha256":"<hex of the whole file>"}   server, last
{"t":"error","code":"not_found|busy|unpaired",..}                 instead of file_info (busy also instead of file_end)
```

- The client asks by identity, never by path. The server looks the identity up in its own library (`Library::audio_file_of`: `tracks.uid`, the stored path, must be a file): a path, `../x`, an empty or an unknown text finds nothing and is answered `not_found`; the connection stays usable. Identities are letters and digits, 64 at most, on both ends, so one can never make a path outside the receiver's folder.
- A file is read one chunk at a time on the server (the library lock is not held while it goes out) and written one chunk at a time on the client: memory is one chunk, whatever the size (a test sends 8 MiB + 17 bytes, over the frame cap). A chunk is 1 MiB: far under the 8 MiB frame cap and small enough for steady progress.
- Mac refuses while a deck plays: the gate is asked before the file and before every chunk (`busy`, as for the metadata pull). A deck started mid-transfer ends it; the partial copy stays.
- Pinned devices only: a device the computer does not know gets `unpaired` for a file request as for a pull.

### Storage, resume, verification

- Destination: `Documents/Imported/From <computer name>/` (`storage::imports_dir()`), the app's own copies like imported folders: "Storage" cleanup and `empty_imports` remove them. Names: `Artist - Title.ext` from the computer's tags, cleaned of separators and characters a file system refuses (`audio::clean_name`), ` 2`, ` 3`... when taken.
- While a file arrives it is `<uid>.part` in that folder. A cut connection reconnects (up to 5 times without a byte arriving) and sends `offset` = the part's length; a stop, a cancel or a closed app leaves the part, and the next "Copy audio" resumes it. An offset past the end makes the server start from 0.
- Verified before accepted, over the bytes on disk (a resumed prefix is re-hashed first): (1) SHA-256 of the whole file equals the one the server computed while sending; a mismatch on a resumed file throws the part away and fetches once from byte 0, a mismatch on a file fetched whole is a failure of that track; (2) the track's own identity hash (the lazy content hash, `storage::Hasher`, computed in the same loop) equals the identity that was asked for, so a file the computer changed after identifying it is refused. Only then `<uid>.part` becomes `<uid>.<ext>`, and the sink renames it, adds it to the library (`add_read_files`, tags read from the file) and gives it the verified identity (`Library::set_track_uid`, without hashing it again). The computer's cues, ratings and tags then apply through the existing match by identity (a track with cues of its own keeps them).
- Skips: a track already here by identity is skipped (asked again just before each file, since the identity worker may have finished meanwhile). Own tracks not identified yet look absent: while this device is still identifying, the screen says a file it has may be copied again.
- One bad track does not stop the others (`not_found`, a mismatch, a file that cannot be added): it is listed with the reason at the end. A full disk (`StorageFull`) stops the run at once and is not retried.

### Limits and checks before starting

- Per-playlist size comes from the tracks' file sizes (`filesize_kib`, a new tolerant column of `remote_tracks`; an older computer without it gives "of unknown size"); a track appearing in two kept playlists counts once.
- Confirmation above 500,000,000 bytes (`audio::CONFIRM_ABOVE`), with the existing `modal::Ask`.
- Free space is asked of the volume where the copies go (`df -Pk` on desktop, `NSFileManager` on iOS; none on Windows: then the copy goes on and a full disk stops it cleanly). Needed = sum of sizes + 200 MB margin; short: nothing starts and the message has both numbers.
- The screen stays awake during a transfer (the audio worker is the same job slot as the pull, so `pulling()` covers it). Nothing touches the audio callback.

### Persistence

New: table `remote_keep(device, node_key)` (`CREATE IF NOT EXISTS`, kept by a fresh pull, dropped by "Forget" of the computer) and the `filesize_kib` column of `remote_tracks` (added by `migrate` to older files; an older row reads without it). No settings were added. Protocol version 2 with minimum 1: a version 1 peer still pulls the metadata.

### Tests

`cargo test -p fades-wifisync` (52): over loopback and TLS with real files: a file over the frame cap in chunks (progress steps never over a chunk), skip and per-track failures (unknown identity, a path as identity), only-identities (paths and traversals answered `not_found`, connection reusable), resume from a partial file (only the rest crosses), a damaged partial file thrown away and refetched, a file changed after identification refused, a connection cut mid-file resumed (every byte crosses once), a stop keeping the partial file and the next run finishing it, gate before and during a transfer, an unpaired device, a full disk. `cargo test -p fades-library remote` (11): `audio_file_of` finds only library files by identity, `set_track_uid`, kept playlists, the size column and an older row. `cargo test -p fades-app wifi_sync`: the rules (plan, threshold, room, names, free path, progress) and whole-app tests with two apps in one process (a kept playlist's audio comes over and the Mac's cues apply to the copy; a big copy asks first; no room refuses before anything is copied; a deck playing refuses and the next try works).

### Not verified

Nothing ran on a real iPad or over a real Wi-Fi: throughput of large files over TLS on iPadOS, the iOS free-space call (`NSFileManager`, compile-checked only), the screen staying awake for a long transfer, backgrounding the app mid-transfer (the transfer ends with the connection and resumes later), the Files app showing the copies, a real cleanup of copies. The confirm question and the Keep list were never looked at on a screen.

### Trying the audio transfer by hand

1. Mac: Share this library on, tracks identified (as for stage 1b), make a playlist of a few tracks. iPad: paired and pulled, COMPUTERS shows the playlist.
2. iPad: Preferences, Fades Sync, under the Mac open "Keep on this device", tick the playlist: it shows "N tracks to copy, SIZE; M here already".
3. Press "Copy audio": a bar with the bytes and "Track 3 of 12: Artist - Title" appears; the screen stays on. When it ends, the tracks are in the library and the Mac's cues show when you load one from the Mac's playlist; the Files app shows `Fades/Imported/From <Mac>/`.
4. Cancel in the middle, press "Copy audio" again: it goes on from the partial file. Switch Wi-Fi off for a few seconds in the middle: it reconnects by itself (or says to try again).
5. Start a deck on the Mac and press "Copy audio": it says a deck is playing. Tick a set bigger than 500 MB: a question asks first. Fill the iPad (or choose more than it has free): it refuses with the numbers.


## Stage 3: send and accept (built 2026-12-08; replaces the standing-guest design)

Decided by the User on 2026-12-07 and changed on 2026-12-08: sharing with other people is not a standing grant any more. Nobody is a "guest", there is no invitation, no QR or code, no list of shared playlists, no "Fades Share" page. One person **sends** one thing to one nearby device, and the other person **accepts** it. Over the internet, two-way merge, automatic pull and accounts stay out of scope. The earlier design (guest role, `&r=g` invitations, per-guest playlist grants, "Share mappings" tick list) was removed from the UI, the server and the store; an old `wifi-sync.json` that still has `guests` or `shared_playlists` loads without error and the fields are ignored. The wire stays tolerant and its version is not bumped: the `pair` message keeps its optional `role`, but `guest` is refused.

### The design in 15 lines

1. Sending starts where the thing is: "Send to..." in a playlist's right-click menu in the library tree (regular playlists only: not folders, smart lists or hidden `_` lists), and next to Duplicate in the Mapping row of the controller page (a table of the person's own; the stock table is not sent). Kits and sets can be added later: an offer has a `kind`, today `playlists` or `mapping`.
2. The popup lists receivers found with Bonjour (`_fades-share._tcp`, by device name; the TXT record carries the whole certificate fingerprint). There is no typed address, no code and no QR: discovery is mDNS only.
3. It says what goes (names, track count, size, "audio files included") and that the other person keeps a copy, then Send. The status runs: sending, waiting, declined, accepted and copying, done, or failed in plain words.
4. The sender connects to the receiver (mutual TLS 1.3, the receiver pinned by the fingerprint from the announcement) and sends `offer{token, kind, title, count, bytes, audio, port}`. The receiver answers `offer_ok` or one uniform `declined` (it never says why: off, blocked, full and rate-limited look the same).
5. The token is random (256 bits), single use, valid for one offer and 10 minutes at most. The sender's server serves exactly that offer to exactly the device that was offered (its fingerprint is bound), and nothing else: not the library, not other playlists, not settings. Unknown, expired, used, cancelled and declined tokens all get the same `not_found`.
6. The receiver sees "Sam wants to send you "Warm-up" (24 tracks, 180 MB, with audio)" in a popup anywhere in the app, with Accept, Decline and Block this device. It never blocks audio, and Enter and Esc do not answer it, so a key meant for a text field answers nothing. Offer text is untrusted: control characters are removed and it is cut at 100 characters; at most 4 are pending, a repeat of the same token is dropped, an offer expires after 10 minutes, and a sender may make 3 per minute (by certificate fingerprint).
7. Nothing is read or copied before Accept: not a table, not a track, not a byte of audio. Decline sends `answer{decline}` and leaves no trace on either side. Block this device does the same and remembers the fingerprint: a blocked sender is dropped before anything is shown. The blocked list is on the Fades Sync page with Unblock.
8. After Accept the receiver connects back to the sender (the address of the offer connection and the offered port, pinned to the sender's fingerprint) and sends `answer{accept}` bound to the token and its own fingerprint, then the usual pull, file and item messages. The server resolves access from the offer on every request and cuts the connection when the offer ends (cancelled, expired, finished).
9. Playlists land where received playlists always did: the library's RECEIVED header, audio in `Imported/Received from <giver>/`, tracks already owned (matched by identity) not copied twice, the room checked first. The Accept press is the consent for the copy, so the audio follows by itself. "Forget" on the page removes the giver's rows.
10. A mapping is taken as an unused table "Name (from Giver)", exactly as Import did: checked again for anything personal on the receiver (comments stripped, no path or e-mail address), never in use, never changes the selected controller, and refused with the reason when the receiver has no controller of that name. The Accept press is the import consent.
11. The sender's deck gate stays: a deck playing refuses every request. The refusal is written on the offer, so the sender's popup says "a deck is playing" instead of a bare failure.
12. Receiving is **off by default** and nothing listens or is announced until it is on. It is one switch, "Receive from other people", on the Fades Sync page, with "Turn off after: 1 hour / 12 hours" (default 1 hour, no "never"). The page shows the time left ("Receiving, off in 47 min"). When the time is up the switch goes off by itself, the listener and the announcement stop, and the person is told ("Receiving turned off after 1 hour") in a toast and on the page.
13. The end is stored as an absolute time (`receive_until`, seconds since the epoch), so closing and opening the app never extends it, and whatever is stored is cut to the longest choice (12 hours), so an edited file cannot make it last longer. The sums are pure functions in `wifi_sync/timer.rs`.
14. The sender's server starts when an offer is sent and stops when no offer is live, and Receive and the device sync are off. Nothing stays open or granted afterwards.
15. How devices are reached is behind a small enum (`wifi_sync/transport.rs`): the local network with Bonjour is the only way today. A second switch, "Also receive from Windows, Linux and other systems (same Wi-Fi)", is planned for when a no-Wi-Fi Apple "Nearby" transport exists, and it comes with that transport; it is not built and not shown.

### Where it lives

`crates/wifisync/src/offers.rs` (the sender's registry of offers and the receiver's inbox: tokens, sanitising, limits, blocked list), the offer messages in `wire.rs`, `server.rs` (`Who::Offer`), `client.rs` (`offer`, `answer`, `with_token`), `discovery.rs` (`_fades-share._tcp`). In the app: `wifi_sync/{send,receive,timer,transport,request}.rs`, the popups in `app/wifi_popups.rs`, the "Receive from other people" part in `prefs/wifi_receive.rs`, the menu entries in `browser/tree.rs` and `controls/tables.rs`, the received-mapping import in `app/wifi_things.rs`.

### Tests

- `cargo test -p fades-wifisync` (82), loopback over TLS: the offer reaches the queue with the connection's address; Accept takes exactly the offered playlist with its audio and then the token is spent; a token for offer A never serves offer B's tracks; no token, a wrong token and another device all get the same `not_found`; declined, cancelled, expired and used tokens look alike; a cancelled offer cuts an open transfer; a blocked sender is dropped and Receive off takes nothing; bad offers never reach the queue; the sender's deck gate refuses and writes the note; with the devices switch off only offers are answered; the old guest role is refused; unknown message tags still read.
- `cargo test -p fades-app wifi_send` (13), whole app, two apps in one process: Receive off means no listener and no announcement; the timer turns it off by itself and says so; a restart or an edited file never extends it; nothing is taken before Accept and Accept brings exactly the playlist with its audio; Decline leaves no trace; a blocked device is dropped before any popup until Unblock; closing the popup cancels an unanswered offer; a deck playing on the sender is said in its popup; an accepted mapping becomes an unused table and nothing changes before Accept; a mapping for a controller the receiver lacks is refused with the reason; a personal mapping cannot be sent; Enter and Esc answer nothing; the Send popup opens only for a regular playlist.
- `wifi_sync/timer.rs` (4): countdown and end, no way to an unlimited time, restart never extends, the words. Preferences pages (each section on exactly one page, no Fades Share page, Fades Sync always shown).
- iOS compile check.

### Not verified

Nothing ran on a real device, a real network or Bonjour, and the screens (popups, the Send menu entries, the Receive part of the page) were never looked at. The receiver list comes from Bonjour on a real network only. The post-hoc "Copy audio" and "Pull again" buttons of the old design are gone: audio is copied once, right after Accept.

### Trying it by hand

1. Receiver: Preferences, Fades Sync, switch on "Receive from other people" (1 hour). Sender: right-click a playlist in the library, "Send to...".
2. Sender: choose the receiver's name, read what goes and press Send.
3. Receiver: the popup appears: Accept, Decline or Block this device. After Accept the playlist is under RECEIVED and its audio in Imported, Received from the sender.
4. Sender: Preferences, Controllers, "Send to..." next to Duplicate sends the mapping table in use; the receiver finds it as "Name (from Sender)", not in use.
5. Receiver: wait for the time to run out (or switch off): nothing listens and the page says "Receiving turned off after 1 hour".

## Stage 4: mappings, kits, preferences (built 2026-12-08)

The Preferences section "Wi-Fi Sync" became the page **Fades Sync** (the person's own devices, and at its end "Receive from other people"), always in the list and sorted by title with the others. The "Sync" page keeps only the clock. Settings keep their names (`wifi_sync`, `enabled`, `name`); three fields were added, all off by default: `sync_mappings`, `sync_kits`, `sync_prefs` (the ids of the Preferences pages whose settings travel).

### What the User does

Fades Sync, "What to sync": switch on Controller mappings, Kits, and the pages of Preferences to sync (Decks, Mixer, Library, Next, Effects, Sampler, Features), on both devices. Under it each paired computer has "Take now". It looks at what the computer has, and a box lists what differs (names, counts, "replaces your table of that name", the settings that differ), with Replace and Keep mine. Nothing is replaced before Replace. Replace first writes a backup folder (`sync-backups/` beside the settings file: the old bytes of everything replaced and a manifest, the newest ten kept), then puts the things in. "Put back what I had" puts the newest backup back (and takes away what was only added), then deletes it, so a second press goes one replacement further back. The direction stays one way: the device that takes gets the other's copy, no merge. The computer must have the switch on for a category too: a device gives and takes a category only when its switch is on.

### Protocol (version 3; min stays 1)

New optional messages in the same tolerant style: `items{cat}` / `item_list{cat, items[{name,size,sha256,at}]}`, `item{cat,name}` / `item_data{cat,name,size}` + chunked blob frames + `item_end{cat,name,sha256}`. Categories: `mappings`, `kits`, `prefs`. Each item is verified against the SHA-256 of `item_end` and of the listing; a cut connection reconnects and goes on with the item it was at. An older peer answers that it is too old. A device may read any category. Another person's device, holding the token of one accepted mapping offer, reads only that table, from the sanitised copy the app publishes for it. Anything else, an unknown name and a name that is not offered get the same `not_found` text (no oracle); access is checked on every request.

### What travels

- **Mappings** (`.fmap` text per table): by controller kind and name and the table's own name, never by MIDI port or device number (the export strips them). A table goes under a controller of that name that this device already has, in place when it has the same name, otherwise as a new table that is not in use; if there is no such controller it is skipped and said. Which controller is selected and which table is in use never change. The stock tables (the rows the app ships) are not synced.
- **Kits** (`.fkit` bundle per kit): by folder name with the SHA-256 of the bundle (a bundle is made the same way everywhere, so equal kits give equal hashes). A kit is written whole beside the old one and swapped in, so a failure leaves the old kit. A kit over 48 MiB is not synced. Not resumable: a cut transfer starts that kit again (the audio code is built around library tracks and could not be reused as it is).
- **Preferences**: an ALLOWLIST in `wifi_sync/portable.rs`, one list per Preferences page. Never synced, in the `NEVER` list: audio devices, routing, buffer and sample rate; music folders and every path; controller selection, MIDI ports and the controllers' own options; secrets (not in `Settings` at all); the stem model and caches; window, layout and screen state, saved layouts; recording settings and paths; the Wi-Fi sync settings themselves; add-on settings; anything per device. Some settings are copied from the running app every frame (`deck_tempo_ranges`, the FX panel mode and snapshots, the browser's columns): they are in `NEVER` until each is pushed into its owner. A test (`every_settings_field_is_decided`) fails when `Settings` gets a field that is in neither list; another checks that a payload with extra keys changes nothing outside its page.

### Where it lives

`crates/wifisync/src/items.rs` (wire items, hashing, server source trait), `crates/app/src/wifi_sync/things.rs` and `things/{worker,manager,backup}.rs` (what this device gives, the take worker, the review, backups), `wifi_sync/portable.rs` (the allowlist), `controls/sync.rs` (tables as items, replacing, import, sharing check), `kits/sync.rs`, `app/wifi_things.rs` (replacing and putting back, on the screen's thread, from `preferences()` so a preference that arrives goes through the same changes as one the person made), `prefs/wifi_what.rs` (the screens).

### Tests

- `cargo test -p fades-wifisync` (82, 11 new in `tests/items.rs`): lists, fetch, resume after a cut, hash checks, one offer's table only, no oracle.
- `cargo test -p fades-app --lib wifi_things` (4): off by default, a take shows what differs and replaces nothing until Replace, backup and Put back, categories off here or there are not taken, kits whole and removed on putting back, (the guest tests moved to `wifi_send`).
- `portable` (9), `controls::sync` (8), `kits::sync` (5), `backup` (3), Preferences pages (each section on exactly one page, Fades Sync always shown, sorted).

### Not verified

Nothing ran on a real device or network; the screens were never looked at (no snapshot). The computer's copy is published every five seconds (and when a switch or a ticked mapping changes), so a change made in the last seconds may not be seen by a take. Putting back goes only to the newest backup. A table for a controller this device does not have is skipped, not stored.

## Send a mapping (built 2026-12-08; replaces "Fades Share: mappings")

A mapping table is sent like a playlist (see Stage 3): "Send to..." beside Duplicate in the Mapping row of the controller page, for a table of the person's own. A table that holds a folder path, a drive path, a `file://` link or an e-mail address in any text (names, key names, scripts) cannot be sent and the popup says why; comments are always removed from the copy that is sent. A `.fmap` holds: the controller kind and model, the table's name, the rows (inputs, actions, scales, encoder and gate settings), LED outputs, 14-bit pair ranges, and per row an optional `script`; ports and device numbers are taken out by the export. The receiver checks it again, and after Accept it is added as a new table "Name (from Giver)" under a controller of that name that the device has (else refused, and the sender's popup shows the reason). It is never in use and never changes the selected controller.

Trying it by hand is step 4 of "Trying it by hand" in Stage 3. Own devices: on both, Fades Sync, What to sync, switch a category on; on the second, Take now, read the box, Replace; try Put back what I had.

Not verified: all of it on real devices, with Bonjour and the screens.

## Backup (built 2026-12-08)

One zip per device and day in a folder the person picks (default: the data folder's `Backups`): `Fades Backup <device> <YYYY-MM-DD>.zip`. It holds a consistent copy of the library (`VACUUM INTO`, so it is safe while the app runs), the settings files, mappings and kits, and `manifest.json` as the last entry (SHA-256 and size of every entry). It is written to a `.part` file, read back and checked, then renamed; a second backup on the same day replaces that day's file. Never in it: pairing keys, tokens, caches, recordings, audio. "Include waveform data" (default on) leaves out the large waveform and similarity tables when off; they are rebuilt by analysis.

When: automatically only when the app starts, at most once per local day, waiting until no deck is playing, on a background thread. A "Daily backup" switch (default on), "Back up now" and the last result are on the Fades Sync page.

Retention, after each verified backup and per device, only for files with our name and a valid manifest: every day of the last 7 days, then the newest of each calendar month for 6 months; older ones are deleted, but never the newest. On iOS no backup of the library is made.

Restore, from the list or from a file: a dry run shows what is in it, the restore builds a NEW library file, what is here is first backed up as an archive in the backup folder (not on iOS), and the swap is atomic. Settings go through the same backup as "Take now" (kept in `sync-backups`); this device's own audio and folder settings are restored only when ticked. The Wi-Fi undo covers kits only; a restart is advised after a restore. Entry names, symlinks, entry counts and sizes are checked (hostile or oversized zips are refused).

To keep copies off this computer, let a compatible sync tool carry this folder, or use the built-in connection when it exists.

Not verified: the screen, a real iPad, a real Syncthing carrying the folder. Low priority for the background thread is applied only on iOS (no `unsafe` on desktop).

## Identity burned into the tags (built 2026-12-08)

The first identity of a track, the hash of its audio file's bytes, goes stale at the first tag write (any tag edit changes the bytes), after which the sender answers "changed" and the receiver refuses the file. The identity now lives in the file's own tags instead.

- **The field is `FADES_UID`**, our own hidden field: an ID3v2 `TXXX` frame described `FADES_UID` (mp3, wav, aiff), the Vorbis comment `FADES_UID` (flac, ogg, opus), the MP4 free-form atom `----:com.fades:FADES_UID` (m4a, aac, alac). Its value is a random UUID v4 as 32 lowercase hex characters (so it still passes `wifisync::audio::valid_uid`).
- **Reading:** `Library::track_uid(id)` returns the stored identity; with none it reads `FADES_UID` from the file (`fades_library::tag_uid_of(path)`, validated as 32 hex), and only then falls back to the content hash.
- **Burning:** `Library::burn_uid(id) -> BurnOutcome` (`Burned(uid)`, `AlreadyHad`, `Unsupported`, `Failed(reason)`). The write is made on a copy beside the file (`.fades-burn-*.<ext>`), read back (the identity, and the same audio length), given the original's permissions and modification time, and renamed over the original. Any failure removes the copy and leaves the original untouched; a file written by someone else meanwhile is not replaced. Other tags and pictures are kept (only that one field is set). Read-only files, formats without a writer, files the tag reader cannot parse and files that are not there keep the content hash; the first three are marked (`tracks.uid_burn = 'skip'`) and not tried again, a `Failed` is tried again on the next pass.
- **Old identities:** the burned identity replaces the hash in `tracks.uid`; the old one is kept in the new table `uid_aliases(old_uid, track_id)` (created by the library's migration; `tracks.uid_burn` is a new column too). `track_by_uid` and `audio_file_of` find a track by either. A device that still lists the old identity asks, and the sender answers "changed" (the next listing carries the new one).
- **Sender (`serve_file`, `uid_still_holds`):** a file with a burned identity is checked by its tag, never re-hashed: tag equal to the asked identity serves, otherwise "changed". A file with no tag keeps the hash check.
- **Receiver (`audio::finish`):** after the sha256 check, the wanted identity must be the hash of the received bytes (legacy), or the `FADES_UID` of the received `.part` file; else refused as before.
- **The pass (`wifi_sync/hasher.rs`):** with the setting on, the existing background identity worker calls `burn_uid` (then, for what could not be burned, the hash), on its own thread, never while a deck plays, with a pause of 250 ms after each written file (4 files a second at most), only on tracks with `uid_burn IS NULL` (so it resumes where it stopped). Never on the iPad.
- **Setting:** `wifi_sync.burn_identity`, on by default (an older settings file without it reads as on), the checkbox "Write an identity into my tracks' tags" on the Fades Sync page. Off, sync never modifies an audio file and tracks are identified by their content hash.
- **Tag edits:** the app writes tags only through `fades_library::tags::write`, which keeps unknown frames/atoms/comments; a test checks `FADES_UID` survives it for mp3, wav, flac, opus and m4a.

Not verified: real files from a library (tags with odd layouts, very large files, network drives), Vorbis (`.ogg`) files (same code as opus, no fixture), aac/alac in other containers, a real iPad or computer, and the app's other tag writers running at the same moment as a burn (the check for a file written meanwhile narrows the window, it does not remove it).

## Identity from the audio only, nothing written (2026-12-13)

Burning is gone: every write changed the file's bytes and modification time, so backups copied the file again and any hash of the whole file changed. Fades no longer writes identities into files, and the setting `wifi_sync.burn_identity` and its checkbox are gone (a settings file that still has the field, true or false, reads as before, the rest kept).

- **The identity is the hash of the file's audio only** (`fades_library::audio_hash`, the spans from `fades_formats::payload`): MP3 without its `ID3v2`, `ID3v1`, APE, Lyrics3 and appended tags and without the Xing/Info/VBRI header frame (no music in it, and header-fixing tools rewrite it); FLAC frames after the metadata blocks; Ogg packets without the comment header and without the page framing (page numbers and checksums move when the comment header changes size); MP4 `mdat` payloads; the WAV `data` and AIFF `SSND` chunks. Other formats: the whole file, as before. Tag edits (ours or another program's) leave it as it is, and two copies of the same audio with different tags have the same identity.
- **Kept from earlier versions:** a `FADES_UID` already in a file is still read and kept (never written). A whole-file hash stored in a library stays the track's identity while the file is unchanged; `uid_still_holds` accepts a file whose audio hash or whole-file hash is the identity. When neither matches (the file was written to since), the track takes its audio hash and the old identity goes to `uid_aliases`, so a device that still lists it is told "changed" and the next listing carries the new one. No pass re-keys the library: the iPad's copies and friends' lists keep matching the identities they have.
- **Receiver (`audio::finish`):** the wanted identity must be the whole-file hash of the received bytes, the audio hash of the received `.part` file, or its `FADES_UID`.
- **The pass (`wifi_sync/hasher.rs`)** only reads: tracks without an identity get their audio hash.

Not verified: a real iPad or friend's device. Known gap: a track identified by an earlier version (whole-file hash) and the same audio identified by this one on another device (audio hash) do not match until the first file is written to.
