# Fades Sync over the Syncthing protocol (BEP): what it buys, what it costs

Status: PLAN ONLY (2026-12-08). No code changed. Research was done on 2026-12-08 against docs.syncthing.net (spec v2.1.0), the syncthing/syncthing and syncthing/docs repositories, and github.com/juice094/syncthing-rust. Every claim marked "unverified" was not confirmed in a source.

Goal: (a) a Syncthing on the User's NAS backs up the Fades data, (b) maybe the User's own devices sync through it. Fades keeps its own link (`crates/wifisync`) for device-to-device; this plan is about adding a second, standard path.

## 0. Summary

1. Raw SQLite can not be carried by any file sync, so the first and unavoidable piece of work is a **snapshot folder** (plain files in Fades' own formats, a manifest with SHA-256 per file, restorable on a fresh device). It is the same work in every option (about 10 to 12 days) and it already delivers the NAS backup when the User's own Syncthing carries the folder (option D).
2. **BEP itself is feasible in Rust in a small footprint** (about 15 days for send-only backup, about 28 for send plus receive/restore, both on top of the snapshot work). The protocol is documented, licence-clean for us, and the pieces `crates/wifisync` already has (rustls identity, SHA-256 certificate fingerprint, framing discipline, caps) cover about a third of the plumbing.
3. **The iPad can only sync while Fades is open.** No option changes that. Local (UDP) discovery needs Apple's multicast entitlement; "type the NAS address" does not.
4. Recommendation: **D first (stage 1, approve), then A send-only (stage 2), then A receive/restore (stage 3).** Not B, not C.
5. The cost of BEP over D is mostly interop risk and long-term maintenance of a protocol we do not control, not licensing.

## 1. Licence and trademark

| Item | Finding | Source / status |
|---|---|---|
| BEP spec text (docs.syncthing.net/specs/bep-v1.html) | Lives in the repository `syncthing/docs`. Its README says: "All documentation and protocol specifications are licensed under the Creative Commons Attribution 4.0 International License." No separate LICENSE file was seen in the listing. The rendered page carries no licence line, only "Edit this page on GitHub" and the version (v2.1.0). | Verified (README of syncthing/docs). A CC BY 4.0 text may be implemented freely; only copying the text itself needs attribution. We will write our own words, so we copy nothing. |
| Implementing a protocol from its public spec | A protocol is not copyrighted; implementing it needs no licence from the spec authors. I found no patent statement from the Syncthing project. | Law as I understand it; I found no project statement either way. **Not established: any patent position.** Not legal advice. |
| Syncthing code | MPL-2.0 (GitHub reports `MPL-2.0`; the file header is the standard MPL notice, "This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0"). The LICENSE only contains Exhibit B as part of the licence text; the source files I looked at (`protocol.go`, `luhn.go`, `deviceid.go`) do NOT carry the "Incompatible With Secondary Licenses" notice. | Verified on three files; **not checked on every file**. |
| MPL-2.0 against GPL-3.0-or-later | MPL-2.0 section 1.12 names GPL 2.0 or later (so GPL-3.0) as a Secondary License, and section 3.3 lets us distribute MPL code inside a Larger Work under that licence when the code is not marked Incompatible. Obligations that remain: MPL files we copy keep their MPL notice and stay available in source form; modifications to those files stay MPL-covered. | Verified in the LICENSE text. |
| `proto/bep/bep.proto` (278 lines, in the Syncthing repo, no per-file header, so it falls under the repo's MPL-2.0) | Option 1: write our own `.proto` (or prost-derive structs) from the spec, with field numbers taken from it (field numbers are the wire format, not expression). Option 2: copy the file verbatim and keep it as an MPL file with a header. **Recommended: our own file**, then no MPL file is in our tree at all. Note the real file uses `buf.validate` annotations and has fields the spec page lacks (Hello `num_connections`, `timestamp`): read the real proto, not only the page. | Verified file contents. |
| Device ID check-digit algorithm | The docs page only says "check digits are added" and points to a forum thread. The real algorithm is in `lib/protocol/luhn.go` + `deviceid.go` (MPL-2.0): SHA-256 of the DER certificate, base32 (RFC 4648 alphabet, padding removed, 52 characters), cut into 4 groups of 13 characters, each group followed by one check character, 56 characters in all, shown as 8 groups of 7 separated by "-". The check function is a variant of Luhn mod 32 over the alphabet `A-Z2-7` (factor 1,2,1,2...; each addend is `a/32 + a%32`; check = `(32 - sum%32) % 32`). | I re-derived the check characters of the docs' example ID `MFZWI3D-BONSGYC-YLTMRWG-C43ENR5-QXGZDMM-FZWI3DP-BONSGYY-LTMRWAD` with a 6-line script in my own words: all four groups match (C, 5, P, D). So we can implement it from this description and test it against that ID without copying any MPL code. |
| Community crate `juice094/syncthing-rust` | `LICENSE` is the plain MIT text, "Copyright (c) 2026 juice094". Its README also offers "MIT + Commercial" (a separate paid support/commercial agreement in `LICENSE-COMMERCIAL.md`); the commercial file does not restrict the MIT grant. If we copy or depend on code from it we must keep: the copyright line and the MIT permission notice "in all copies or substantial portions", in `NOTICE` (our repo already has one) plus in the copied files. MIT code inside a GPL-3.0-or-later program is fine. Its own crate manifests do not state a licence per crate (`publish = false`, workspace version 3.0.5). | Verified (LICENSE, LICENSE-COMMERCIAL.md, Cargo.toml of `bep-protocol`). Created 2026-04-15, last push 2026-11-30, 10 stars; one maintainer. `bep-protocol` depends on the workspace crates `syncthing-core`, `tokio`, `parking_lot`, `uuid`, `chrono`: it is not standalone and not on crates.io. |
| New crates we would add | `prost` (Apache-2.0), `lz4_flex` (MIT) for reading LZ4 blocks (the spec says compression is LZ4 block with a 32-bit length prefix). Neither is in `Cargo.lock` today. `rustls`, `rcgen`, `sha2`, `mdns-sd` are already there. | Licences from memory of the crates: **verify with `cargo deny`/`scripts/check.sh` before adding.** |
| The name "Syncthing" in Fades | No written trademark policy found (searched; `syncthing.net/trademark/` returned 404). Only forum posts, by a user named imsodin whose role I could not confirm: "Don't use our name syncthing if you publish your proprietory solution (if it's FOSS, please ask first)" (2024-04-15), and in another thread "As long as the project actually does interact with Syncthing, I don't think there's an issue per se" with a note that names should be distinctive. | **Not established: any binding rule.** Plan: use the name only as a plain statement of compatibility ("works with a Syncthing folder", "Syncthing device ID"), never in Fades' own product or feature name (so not "Syncthing Sync"), never the logo, and no suggestion of endorsement. Because Fades is FOSS, open a short issue or forum post to the project before release (cost: one hour, answer unknown). |
| Our AGENTS.md rules | Two rules need a ruling from the User: "never mention where a piece of logic comes from" and "no names of other applications". They were written about DJ apps; Syncthing is a protocol peer, and the UI has to say what the user types ("the device ID from your Syncthing"). See question Q6. | Decision needed. |

What we must keep if we copy nothing from either project: nothing (CC BY 4.0 attribution only applies to copied text). Credit line in `NOTICE` is still polite and recommended: "Interoperates with Syncthing (MPL-2.0) using the public Block Exchange Protocol (CC BY 4.0 specification)."

## 2. The smallest BEP that makes "NAS backs up a Fades folder, fresh Fades restores from it"

### 2.1 Pieces

| Piece | What the spec says | What Fades does | Can v1 skip it? |
|---|---|---|---|
| Device ID | SHA-256 of the certificate DER, base32 + check characters (section 1). Our `Fingerprint::of_cert` in `crates/wifisync/src/identity.rs` is already exactly that hash. | Add `DeviceId` with `to_string` / `parse` (typo fixing: Syncthing maps 0 to O, 1 to I, 8 to B, accepts upper or lower case, ignores `-` and spaces). Tests: the docs' example ID, round trips, a flipped character fails. | No. |
| TLS | The spec says TLS 1.3 or higher and that authentication is by certificate (the reference uses the device ID as a pin). The real Go code uses `MinVersion TLS13`, and after the handshake **checks the ALPN result `bep/1.0`** (it only warns when missing; I saw "Peer did not negotiate bep/1.0" as a warning). Both sides present certificates. | Reuse `identity.rs` (ECDSA P-256 via rcgen, already the type Syncthing itself generates by default) and the rustls pattern in `tls.rs`: client verifier pinned to the expected fingerprint, server accepts any client certificate and the code checks the fingerprint. Changes: set ALPN `bep/1.0` on both configs; the certificate's name is irrelevant for pinning but Syncthing uses CN `syncthing` for its own: **measured 2026-12-08: Syncthing 2.2.0 refuses any other name** ("certificate is valid for fades, not syncthing"), so new identities use `syncthing` (section 8.8). TLS 1.3 only stays correct. Keep the BEP identity SEPARATE from the wifisync identity (a different key, a different file) so that the device ID shown to the NAS is not the QR-pairing identity. | No. |
| Hello | 4-byte magic `0x2EA7D90B`, then a 16-bit length, then a protobuf `Hello` (device name, client name, client version; v2 adds `num_connections`, `timestamp`). Sent by both sides before anything else, even if the connection is to be refused. | Send `client_name = "Fades"`, version from Cargo; read and ignore extra fields. | No. |
| Framing | After Hello: 16-bit header length, protobuf `Header { type, compression }`, 32-bit message length, body. Big-endian. Hard limit 500,000,000 bytes per message in Syncthing (`MaxMessageLen`). | Reuse the discipline of `wire.rs` (check length before allocating) but with a much lower cap of our own (for example 16 MiB, since we send blocks of at most 16 MiB; the spec's block table tops out there). | No. |
| Compression | Header says NONE or LZ4; LZ4 body = 32-bit uncompressed length + one LZ4 block. Syncthing compresses messages of 128 bytes or more except Responses in the default METADATA mode. Each device states a compression preference per peer in ClusterConfig. | **Must read** LZ4 (the NAS will send compressed Index messages). Writing it can be skipped: send NONE. Cost: bigger Index messages to the NAS (an Index of a few hundred small files is KB, irrelevant). Add a decompressed-size cap (bomb protection, as `wire.rs` already does for gzip). | Writing: yes. Reading: no. |
| ClusterConfig | Must be the first post-authentication message. Lists the folders both sides share, with `id`, `label`, `type`, and the devices on each folder (device id, name, `index_id`, `max_sequence`, `compression`, `introducer`...). A folder not present on both sides is simply not synced. | Send exactly one folder, the backup folder; list the NAS as a device of it. Accept updates by re-reading; if anything odd arrives, close. | No. |
| Index / IndexUpdate | Index replaces everything the sender has for a folder; IndexUpdate amends. `FileInfo`: name (UTF-8 NFC, "/" separators), type, size, permissions, modified_s/ns, `deleted`, `version` (a vector of counters; counter id = first 64 bits of the device ID), `sequence` (local monotonic counter), `block_size`, `blocks` (offset, size, SHA-256 hash). A random 64-bit `index_id` per folder and the pair {index_id, max_sequence} drive delta exchange. | Send-only: keep a tiny local table (name, sequence, version, blocks) in a Fades-owned file next to the snapshot folder, persist `index_id` and the last sequence; on connect send an Index (full) the first time, deltas later. Without delta exchange we resend a full Index each connect: with snapshot folders of tens to hundreds of files that is trivial, so **delta can wait**; announce `max_sequence`/`index_id` honestly anyway. | Delta: yes in v1 (send `index_id = 0`: "devices not using delta exchange send zero"). |
| Blocks | Block size = smallest power of two from 128 KiB up to 16 MiB with fewer than 2000 blocks (table in the spec). Each block's SHA-256 is in the FileInfo. A receiver must accept other sizes; only those listed are valid. | Same rule on our side (for a 250 MiB library file: 256 KiB blocks). One `sha2` pass per file. | No. |
| Request / Response | Request: id, folder, name, offset, size, optional hash, `from_temporary`, `block_no`. Response: id, data, code (NO_ERROR, GENERIC, NO_SUCH_FILE, INVALID_FILE). Requests are normally for one block. | Send-only: answer Requests from the folder, check the offset/size against the file and answer NO_SUCH_FILE otherwise; verify we never leave the folder root (path traversal check, as `audio_file_of` does). Receive: issue Requests (a few in flight), verify SHA-256 of each block, write to a `.part` file, rename at the end (same pattern as `wifisync`'s audio fetch). | No. |
| DownloadProgress | Advertises partially downloaded files, every 5 s. | Never send; ignore when received. | Yes. |
| Ping / Close | Ping every 90 s when nothing was sent in the last 90 s (Go: `PingSendInterval` 90 s, `ReceiveTimeout` 300 s). Close carries a reason; nothing follows. | Both needed (idle connection). | No. |
| Discovery | See 2.3. | | Partly. |

### 2.2 Folder type, ignores, versioning, conflicts (what the backup wants)

| Question | Answer | Notes |
|---|---|---|
| Fades side type | **send-only** for the backup folder. | Fades never applies remote changes, so a bug or a hostile NAS can not alter Fades' library. |
| NAS side type | **receive-only** (Recommended) or send-receive. | Receive-only never sends local NAS edits back; I could not verify from a source whether a receive-only folder still announces the files it received to a third device (it does, as far as I remember: **unverified**). For RESTORE the same folder on a fresh Fades has to be receive-only on our side, and the NAS must offer its index: test it in the interop run before building the receive side. |
| Deletions | A deleted file propagates as a tombstone (`deleted = true`). To make the NAS copy survive a bug, set **NAS-side versioning** (staggered or "trash can") and, better, never delete in the snapshot folder from Fades except through a visible "prune old snapshots" action. | Versioning is a setting on the NAS folder, not part of BEP. Fades can only recommend it in its guide text. |
| Conflicts | A single writer (Fades device) per folder means no conflicts by design. If two Fades devices write the same folder, files differ in version vectors and Syncthing creates `.sync-conflict-*` copies (default `maxConflicts` 10). **Design rule: each device writes only its own subfolder** (`<device short id>/`), never the same file twice. | Keeps (b), "my devices sync through it", from needing a merge: the merge stays Fades' job when restoring. |
| Ignore patterns | `.stignore` is a Syncthing file local to each device, not part of BEP (not transferred). Fades does not need one. Our temporary files (`*.part`, `*.tmp`) must not be announced: simply never put them in the announced index. | The NAS may add its own `.stignore`. Syncthing creates `.stfolder` (marker) and `.stversions`: Fades must ignore, never delete, those names when it scans. |
| Permissions | Set `no_permissions = true` in FileInfo and the permissions field to 0, so the NAS applies its own. | Matches Syncthing's "ignore permissions" option; cheaper and safe across macOS/iOS/NAS. |
| Symlinks / empty directories | We write neither. Directories must still be announced as FileInfo entries of type DIRECTORY. | |

### 2.3 How the devices find each other

| Mechanism | What it is | Verdict |
|---|---|---|
| Type the NAS address (`tcp://nas.local:22000` or an IP) | Fades dials the NAS directly, the NAS accepts from a known device ID. Works on every platform, including iOS, no entitlement, no UDP. | **v1.** Costs: the user types an address and the NAS device ID once. |
| Local discovery | UDP, port 21027; IPv4 broadcast, IPv6 multicast `ff12::8384`; packet = magic `0x2EA7D90B` + protobuf `Announce { id, addresses, instance_id }`; every 30 to 60 s. | Nice on desktop (listening on 21027 may collide with a local Syncthing: both bind the port, so use `SO_REUSEADDR`/`SO_REUSEPORT`). On iOS needs the multicast entitlement (see section 3). **Stage 4, desktop only, optional.** |
| Global discovery and relays | Internet servers. | **Out.** AGENTS.md says LAN only, no relay, no cloud, no telemetry; so Fades never contacts discovery or relay servers, and cost is that devices can not reach each other outside the LAN (a VPN to the home network works because it is "type the address"). |
| Bonjour (mDNS) | Not part of BEP; Syncthing does not publish it. | Not available for the NAS side. |

Who dials whom: Fades dials out to the NAS (always on). The NAS also dials a known device when it has an address; for a laptop that is rarely reachable, so we do not need to listen at all in v1 (**no listening socket = smaller attack surface**). If the device ID is not yet known to the NAS, Syncthing (from memory, **unverified**) lists the connecting device as a pending device the NAS owner can accept.

### 2.4 What each skipped part costs

| Skipped in v1 | Cost |
|---|---|
| Delta index | Full Index at every connect: fine for tens of files. |
| Writing LZ4 | Slightly bigger metadata. |
| DownloadProgress | Peers do not see our partial downloads. |
| Local discovery | The user types the NAS address once. |
| Listening for incoming connections | The NAS can not start the session; Fades connects when it is open (which is the only time it can on iOS anyway). |
| Folder introduction, encrypted folders (`receive-encrypted`), multiple connections per device | Not needed. |

## 3. iOS

| Topic | Fact | Source |
|---|---|---|
| Foreground only | No iOS app can keep a connection or a daemon in the background; sync happens only while the app is open and for a short time after, plus whatever iOS grants in short background slots (timing is decided by iOS). The only existing iOS client built on the Syncthing engine (Möbius Sync) says the same in its FAQ, and says two iOS devices rarely wake together so iPhone-to-iPad sync is unreliable; users keep an always-on desktop or server. | Web search summary of Möbius Sync's FAQ and forum threads; I did not open the FAQ itself. |
| **Plainly: the iPad can only sync while Fades is open** (screen on, in front), and a transfer cut by the app being suspended resumes at the next opening. Background App Refresh or a `BGProcessingTask` could add a rare short run; **I would not promise any of it**. | | |
| Local network permission | An outgoing TCP connection to a LAN address (the NAS) triggers the iPadOS local-network prompt. `NSLocalNetworkUsageDescription` is already in `scripts/ios-bundle.sh` for wifisync. | The existing wifisync plan. |
| UDP broadcast / multicast (local discovery) | Needs the multicast networking entitlement (`com.apple.developer.networking.multicast`), granted by Apple on request; Bonjour does not need it. The Apple page did not load for me; my reading is from general knowledge (**unverified**), and the existing `docs/wifi-sync-plan.md` says the same. Free developer signing probably can not use it. | |
| Files app | Fades' Documents folder is visible in Files, so a snapshot folder there can also be handled by another app (for example the iPad's Files, or a third-party Syncthing client). | `storage.rs` already puts imports in Documents. |
| Consequence | On the iPad: type the NAS address, connect, send/receive while open. Local discovery stays off on iOS. | |

## 4. The options compared

Common to A, B, C and D: the **snapshot layer**.

| Snapshot work item | Days |
|---|---|
| Format: a folder per snapshot, `manifest.json` (versioned, field-tolerant, SHA-256 and size of every file, device id and name, app version, created time) written LAST, so a half-written snapshot is never valid | 1 |
| Writers: library export in Fades' own format (reuse the export machinery from `crates/library/src/remote.rs`, but include what a backup needs and sync does not: path, play count, history, sample sets, the transients/overview optional because they are rebuildable, 102 MB per the sizes in `docs/wifi-sync-plan.md`), `mappings.json` as `.fmap`, `Kits/*.fkit`, portable preferences (never `secrets.*`, never per-device keys) | 4 |
| Reader and restore: validate manifest and hashes, import into a NEW library file, map tracks by their content identity first and path second, report missing audio, dry-run summary, always back up the current library before swapping (the `Backup/` folder exists) | 4 |
| Retention (keep N, prune by user action only), a Settings page with "Back up now", last backup time, errors in plain words | 2 |
| Tests (round trip on loopback, hash mismatch refused, partial snapshot refused, older and newer manifest read, no secret and no path leak in the portable prefs) | 1 |
| **Total** | **about 12** |

Size reference from the existing plan: metadata plus cues about 30 MB (gzip about 8 MB), with transients and overview about 150 MB; unchanged files are never re-sent by Syncthing (same blocks), so a daily snapshot costs only what changed.

| Option | What it is | BEP days (on top of snapshot) | Total | Main risks | What the iPad does |
|---|---|---|---|---|---|
| **A. Own minimal BEP** (prost + rustls, as wifisync does; community `bep-protocol` read as a reference only) | Send-only first: DeviceId 1, TLS/ALPN 1, Hello/framing/LZ4 read 2, ClusterConfig/Ping/Close 1.5, scan + block hashing + index state 3, serve Requests 2, connection handling + reconnect 1.5, UI (device ID, NAS address, status) 2, interop test harness 3. **About 17.** Receive/restore adds: Index handling 1.5, Request pipeline + verified writes 3, resume 1, tests 1.5 (**about 7**). Optional local discovery on desktop +2 | send-only 17; send + receive 24 (to 28 with discovery and hardening) | 29 or 36 to 40 | Interop surprises (the spec page is not the whole behaviour: the real proto has more fields), a bug that announces a wrong or empty index and makes the NAS delete or version its copy; mitigated by send-only, NAS versioning and manifest-last writing. Long-term: we must follow Syncthing v2 changes. | Dials the NAS while Fades is open; local discovery off |
| **B. Depend on the community crates** | Take `bep-protocol` (about 700 lines on prost) and probably `syncthing-core` and the connection crates by git dependency | saves about 4 days of A, adds 5 to 8 for integration (tokio runtime inside a thread-based app, `publish = false` so a git or vendored dependency, workspace-shaped) | about 28 to 33 | One maintainer, five months old, 10 stars, a Known Issues register of its own (I read its start: a connection race bug fixed in T3.1, claims interop with Go Syncthing v2.1.1 on loopback, **not independently verified**), the repo says its own long-run test is still pending. Supply chain risk for a backup tool. Brings tokio and many crates for 700 lines of value. | Same as A |
| **C. Bundle the Go Syncthing binary (desktop only), drive its REST API** | Fades starts and supervises `syncthing` as a child, writes its config, talks to `/rest` | process lifecycle and config 4, REST client and status UI 3, macOS notarization/Windows signing of an embedded binary and installers 3, source offer and notices 1, hardening so it never does global discovery, relays, NAT traversal or usage reporting (AGENTS.md) 1 | about 12 + 12 = 24 | 25 to 40 MB more per platform; a second daemon next to any Syncthing the user already runs (port 22000 and 8384 conflicts); the iPad gets nothing (Go on iOS is not an option here); MPL-2.0 binary distribution needs the source made available; Syncthing's own defaults conflict with our privacy rules until configured. | Nothing |
| **D. No BEP: Fades writes the snapshot folder, the User's own Syncthing carries it** | Zero protocol code. The User points their Syncthing (Mac, NAS) at Fades' backup folder | 0 | **about 12** | Fades can not tell whether the NAS received it (no feedback); the User has to set up the folder and versioning once; two devices writing at once is avoided by the per-device subfolder. | Fades writes its snapshot into Documents; the iPad's files reach the NAS only through another app (a third-party Syncthing client) or manually; or the iPad keeps pulling from the Mac with the existing Fades link and the Mac's snapshot is the thing the NAS carries (cues made only on the iPad are NOT in any backup in that route: honest gap) |

Risk common to all: a bug in the snapshot writer corrupts the backup silently, or a bad restore overwrites the real library. Controls: manifest written last with hashes; a restore always goes into a new file with a dry-run summary and a backup of the current library first; and a CI test that restores from a snapshot into an empty library and compares row counts and checksums.

Specific to BEP: (1) announcing an empty or wrong index can make the NAS tombstone files (mitigation: NAS versioning, and Fades builds the index only from a snapshot whose manifest verified); (2) accepting data on restore from a compromised NAS (mitigation: every block verified against the SHA-256 in the Index, then the manifest's own SHA-256 verified again before import, since a hostile NAS could send consistent but malicious content: the manifest hash does not authenticate the NAS, only the integrity; an optional signature over the manifest is a later question); (3) a path name from the Index escaping the folder (mitigation: reject `..`, absolute names, and anything not NFC/UTF-8).

## 5. Recommendation and staged plan

**Recommend D now, then A in two steps.** Rationale: the snapshot layer is required in every option and, alone, already gives the NAS backup the User asked for; it can be reviewed without any network code; it turns the BEP question into "does a built-in connection beat telling the User to share a folder?" which the User can answer when they have seen the folder. A is better than B and C: small, ours, offline-testable; B imports a young single-maintainer daemon-shaped workspace; C is desktop only and ships a second daemon.

| Stage | Content | Days | What the User looks at and approves |
|---|---|---|---|
| **1** | Snapshot folder: format, writer, restore into a fresh library, Settings page "Back up now / Restore", all in Fades' own formats. **No BEP.** | about 12 | A real `Fades Backup/<device>/<date>/` folder on disk with a readable manifest; a loopback test that backs up the test library and restores into an empty one with equal counts and hashes; the User points their Syncthing at the folder by hand and sees the NAS get it (option D proven end to end). **STOP: the User approves before any BEP line is written.** |
| 2 | BEP send-only: DeviceId, TLS with ALPN, Hello, ClusterConfig, Index, Requests, Ping/Close, NAS address and device ID settings, status page. Interop harness against a downloaded official binary (section 6). | about 17 | "Back up to NAS" button; the NAS folder fills with the snapshot; a screenshot of the NAS web page showing the Fades device and the folder up to date. |
| 3 | BEP receive and restore: a fresh Fades with the NAS address pulls the folder and restores. | about 7 | A fresh Fades (empty data folder, test library) restores from the NAS via BEP. |
| 4 | Optional: local discovery on desktop, delta index, LZ4 writing, device-to-device via the NAS. | 3 to 6 | |

Total with stage 1 and 2: about 29 days; with 3: about 36; the earlier D-only cost is 12.

### Questions only the User can answer (recommended option first)

- **Q1. What is the first goal?** (a) NAS backup only, nothing else (Recommended); (b) also sync my devices through the NAS; (c) both, merging data changed on two devices. Picking (b) or (c) means the merge work from `docs/wifi-sync-plan.md` stage 2 comes first, not BEP.
- **Q2. Does stage 1 (D) come first and stop for approval?** Yes (Recommended); no, start BEP at once; no, drop BEP and keep D forever.
- **Q3. What runs on the NAS?** Syncthing 2.x, receive-only folder with versioning on (Recommended); Syncthing 1.x; I do not know yet (then Claude asks for the version: 1.x and 2.x speak the same BEP but I verified only the 2.1.0 spec).
- **Q4. What goes into the snapshot?** Library metadata, cues, playlists, mappings, kits, portable settings (Recommended); plus transients and overview (adds about 120 MB, saves re-analysis); plus audio files (156 GB for the Mac library: **not recommended**, a separate decision).
- **Q5. How often?** On demand plus once at closing the app (Recommended); on a timer while Fades is open; every change.
- **Q6. May the UI and docs name the other app?** Say "Syncthing" only as a compatibility statement, never in a product name (Recommended, and a note to the project before release); describe it generically ("a compatible sync folder device") and keep the name out of Fades entirely; ask the Syncthing project first. This also relaxes or keeps the AGENTS.md rule about naming other apps and origins.
- **Q7. The iPad.** Accept that it syncs only while Fades is open (Recommended); or only back up from the Mac and let the iPad pull from the Mac as today; or also pay for a third-party client.
- **Q8. A second device writing the same NAS folder.** Each device in its own subfolder (Recommended); one shared folder with merge (no).

## 6. Interop test plan

Principle: an official Syncthing binary is never in the repository and never required for the normal check.

### 6.1 Tests that run in CI without Syncthing

| Test | What it proves |
|---|---|
| Device ID: the docs example ID parses and prints back; a flipped character, a wrong group length or a wrong check character fails; 0/1/8 typo mapping; `from_cert` of a generated identity round-trips | Section 1 algorithm |
| Hello: magic, length, extra and unknown fields ignored; oversize rejected before allocation | Framing |
| Framing and compression: round trips for all 8 message types, LZ4 block decode with fixed byte vectors (made from the spec's description and checked against the Go implementation once, by hand, in 6.2), a decompression bomb, a truncated header, a header length of 0, a message over our cap | `wire.rs`-style hardening |
| Block size table, block splitting and hashing: 0 bytes, 1 byte, exactly 128 KiB, 128 KiB + 1, 250 MiB boundary (use sparse or a synthetic size function, not a real file) | Section 2.1 |
| FileInfo build from a snapshot folder: names NFC and `/`, permissions flag, deleted tombstones, no `..`, no `.stfolder`/`.stversions`/`.part` files | |
| Two in-process peers over loopback TLS 1.3 (our sender against our own minimal receiver): ClusterConfig, Index, a Request for each block, hash verify, a corrupted block refused, a cut connection resumed, a Request for `../x` refused | Whole state machine without the real thing |
| Fuzz-style table tests with random bytes into every decoder (no panic, no huge allocation) | Hostile NAS / peer |
| Snapshot tests of stage 1 (section 4) | |
| TLS: ALPN `bep/1.0` offered and required; TLS 1.2 refused; a wrong fingerprint refused | |

### 6.2 Interop tests against the official binary (manual or an opt-in job, never default)

1. The User or an agent downloads the release archive of the official Syncthing for the platform into a NEW empty scratch folder (for example `scratchpad/syncthing-bin/`), takes the checksum from the project's published checksum list (`sha256sum.txt.asc` next to the release assets) and compares it, ideally also verifying the signature; no run before the checksum matches. I have not downloaded anything and not verified the file names: Claude checks them at that time.
2. Start two instances with `--home` folders inside the scratch folder, `--no-browser`, GUI on `127.0.0.1` with a random port (NOT 8766 and not 8384, which may be the User's own), the listen address `tcp://127.0.0.1:<port>` and, in the config, `globalAnnounceEnabled=false`, `localAnnounceEnabled=false`, `relaysEnabled=false`, `natEnabled=false`, `urAccepted=-1` (no usage report). Syncthing is started and stopped by its own PID only; the scratch folder is deleted at the end.
3. Stage 2 cases: Fades (send-only) to instance 1 (receive-only): first backup, an unchanged re-run (no re-transfer), a changed file (only changed blocks requested), a deleted file with versioning on (the old copy lands in `.stversions`), a reconnect after killing the instance, a folder the NAS did not accept yet (pending), a wrong device ID (refused), a large file over 250 MiB (block size change), name edge cases (spaces, NFC/NFD, long names).
4. Stage 3 cases: a fresh Fades (empty data folder) as receive-only against instance 1 that holds a snapshot: restore, tamper one byte on the NAS side and check the receiver refuses the block.
5. Record the version used. Re-run on each new Syncthing minor release by hand. A failing interop case is a bug in the plan section 1 or 2 assumptions: stop and report.
6. What a run does NOT need: any network outside loopback; any download besides the one binary.

### 6.3 Not tested at all (stated)

Real iPad over Wi-Fi to a real NAS (needs the User's hardware); Syncthing 1.x; relays and global discovery (out of scope by rule); NAT/firewall behaviour.

## 7. What I could not establish

- Whether the project holds any trademark or brand rule beyond forum comments (no policy page found).
- Any patent statement for BEP; any statement from Syncthing about third-party client implementations being welcome (the docs describe BEP as an open spec, which suggests yes).
- That every file in `syncthing/syncthing` lacks the "Incompatible With Secondary Licenses" notice (three checked).
- Whether a Syncthing receive-only folder announces its received files to a third device (matters for restore through a receive-only NAS folder).
- Whether Syncthing accepts a self-signed certificate with our CN and a plain ECDSA P-256 key without tweaks, and how it shows an unknown device (pending): needs the interop run.
- Version-vector counter rules (how Syncthing chooses the next value; any increasing value is enough per the spec, but the interop test decides).
- The licence texts of `prost` and `lz4_flex`, and whether `scripts/check.sh` accepts them; I did not run it.
- The Apple multicast entitlement page did not load; entitlement conditions are from general knowledge.
- Effort estimates are mine (not measured) and assume one developer who knows the codebase; the interop phase is the least predictable part.
- I read only the first 60 lines of the community repo's `docs/KNOWN_ISSUES.md` and could not confirm its interop claims by running anything.

## 8. Status (2026-12-08): stages 2 and 3 built as a library

The User chose option A with the recommended answers (NAS: a Syncthing 2.x receive-only folder with versioning; 1.x speaks the same protocol; the name appears only as a compatibility statement; the iPad syncs only while Fades is open; one subfolder per device). The crate `crates/bep` (`fades-bep`) implements send-only backup and receive-only restore, dial-out only; see [fades-bep.md](fades-bep.md). Tested only against an in-process test peer; the interop tests against the official program are written (`crates/bep/tests/interop.rs`, `crates/bep/scripts/interop.md`) but **were not run**. Local discovery, delta indexes and LZ4 writing were added later (section 8.1); the app integration (settings, address, "Back up to NAS") is still to do.

### 8.1 Decision of 2026-12-08: Fades Sync must work like Syncthing, over the internet

The User overrides the earlier "no relay, no discovery" scope for **Fades Sync** (the user's own devices): it connects by device ID over the internet, with global discovery, relays and NAT traversal (see the later decision below: on by default as soon as a peer exists, each with an app switch). Bonjour is only for Fades Share (other people), never for sync. Stage 1 of that work is in `crates/bep`: a sync `Node` (listens, dials a peer table, one connection per peer, mutual TLS, `ClusterConfig` exchange, reconnect), the discovery v3 client and the relay v1 client behind traits, all tested in-process. Details and the unverified items: [fades-bep.md](fades-bep.md), section "Sync node".

**Completion pass (2026-12-08, later).** Decisions of the User: relays, global discovery and NAT traversal are **on by default** (constructor default) for a node with at least one peer, each can be switched off, and a node with no peers contacts nothing; local discovery also runs through mDNS/DNS-SD on every platform including iOS (service `_fades-bep._tcp`, only for devices already in the peer table), next to the Syncthing-compatible UDP 21027 announcements (desktop only). Built in `crates/bep`: UPnP IGD, NAT-PMP and PCP port mapping with renewal and removal; the relay pool; UDP and mDNS local discovery; a dual-stack listener, LAN-before-WAN-before-relay dialling and relay-to-direct upgrade; runtime peer and folder changes; and a two-way sync engine (`engine::SyncEngine`: scanning, delta indexes, per-file version vectors, conflict resolver trait, verified resumable pulls, block reuse by hash, send-only / receive-only / send-receive folders, ignore patterns, tombstones, persisted state). Left undone: running `run_backup` / `run_restore` on top of the engine (they share the block primitives only), weak-hash reuse, and every real-world check: nothing was run against a real Syncthing, router, relay, relay pool or discovery server. The unverified list is in [fades-bep.md](fades-bep.md), "Not verified".

### 8.2 App integration (stage 2b, 2026-12-08)

The app now hosts the engine for Fades Sync (`crates/app/src/sync_host`): this device's identity and ID, the device list (add by ID, name and optional address; pause; remove), the three folders, the five network switches (all on by default; broadcast discovery off on iOS), rounds on connect, on arrival and on library edits (never on a timer), and the Fades Sync page. The earlier own-device Bonjour sync (pairing code, QR, camera scan, "Sync from this computer", take and give of mappings, kits and preferences) is removed from the app; Fades Share keeps its Bonjour service `_fades-share._tcp`. The iOS bundle declares `_fades-share._tcp` and `_fades-bep._tcp`. Details: [fades-sync-data.md](fades-sync-data.md), sections 6a and 6b. Nothing of it was run on a real network, a router, a relay, a discovery server or a device.

**Adding a device by QR code (2026-12-08, later).** The QR code on the page holds the device ID alone (no prefix, no name). On iOS, Scan QR code opens the back camera (AVFoundation, `crates/app/src/native_dialog/ios/scanner.rs`; `NSCameraUsageDescription` is back in the bundle) and fills the ID field from the first QR code it reads; a refused camera, no camera, a code that is not a device ID or this device's own ID each say so. Paste ID fills the field from the clipboard on every platform; on iOS, Copy ID and Paste ID go through the system pasteboard. The Mac has no scanner (more than a small addition: a preview window and the camera entitlement), so between a Mac and an iPhone: the iPhone scans the Mac's QR code, and the Mac gets the iPhone's ID by Copy ID on the iPhone and Paste ID on the Mac (through the clipboard Apple devices share), or by typing it. The parsing (`crates/app/src/sync_host/code.rs`) and the page's wiring are tested; the camera and the pasteboard were not run on a device.

**Scope per device (2026-12-08, later).** Each listed device gets the whole library (default) or only some parts: chosen collections and/or playlists (plain or smart). Every track record and the history always sync; playlists with their notes and comments, and the audio files, only for the scope. Each device publishes what it gives each other device in `records/<device>/scope.json`, and the reader applies it. A smaller scope asks Keep (default) or Remove; tracks and audio files are never removed by it. Smart lists bring the collections they name, as a name and its members. Details and the unverified items: [fades-sync-data.md](fades-sync-data.md), section 6c.

**Names and addresses filled in (2026-12-08, later).** A device is added by its ID alone. The name each device sends in its greeting (`Hello.device_name`, surfaced by `crates/bep` as `NodeEvent::Connected { name, .. }`; no change to the crate was needed) is kept in the settings when the person gave none (`SyncDevice.learned`; a typed or renamed name is never replaced; earlier settings read as typed). A device row has Rename and, under a folded Advanced, an optional address. The address is only a dial hint: the node gets it with `dynamic` beside it, so it is tried first and discovery, relays and the local network still find the device; an address change reaches a running node at once. The rule is `sync_host::settings::learned_name`. Tested in-process and over loopback only.

### 8.3 Pairing like Syncthing, and why the devices did not find each other (2026-12-08, later)

**Pairing.** A device is added on one side only. Whenever Fades Sync is on
and **Let other devices find this one** is on (default), the node listens and
announces itself (global discovery, local broadcast, mDNS) even with no device
listed. A device that is not listed and connects completes the secure
handshake and the greeting, is closed before it gets any folder list, index or
data, and becomes a request (`NodeEvent::PendingDevice`); the app asks once
"Device <name> (<short ID>) wants to connect": Accept lists it with the name
from its greeting and the whole library, Reject remembers it (Rejected devices
under Advanced, with Unreject), Ignore for now asks again only after a restart.
Never accepted on its own. Adding a device by ID makes this side dial it, so
the other side is asked. Rules: `sync_host::pending`, `settings::with_accepted`
/ `with_refused`; a loopback test shows the asked side lists nothing and syncs
nothing until Accept, then syncs.

**What is contacted (privacy).** With the switch on: the discovery servers
`discovery-announce-v4.syncthing.net`, `discovery-announce-v6.syncthing.net`
(this device's ID, from its certificate, and its addresses) and
`discovery-lookup.syncthing.net` (the IDs of listed devices), the relay pool
`relays.syncthing.net` and a few relays from it, the router (port mapping), and
this network (broadcast, mDNS). Each can be switched off on the page. With the
switch off and no device listed, nothing contacts the network and nothing
listens.

**Discovery mismatches fixed.** The default servers were wrong
(`discovery-v4/-v6.syncthing.net/v2/?noid`, from memory) and every server was
used for both announce and lookup; now the three defaults of Syncthing's
`lib/config/config.go`, each used for its role (`noannounce` / `nolookup`).
Only 204 counted as an announce success; now any 2xx. An unknown device now
gets a greeting without our name, as Syncthing does. Local discovery v4, the
relay protocol v1 encoding and field order, and the relay pool endpoint and
JSON matched and are unchanged. Details: [fades-bep.md](fades-bep.md),
"Not verified".

**One real lookup.** The Mac's own device ID was looked up once at
`discovery-lookup.syncthing.net`: 404, not known. A throwaway identity
announced to both announce servers and was found 20 s later with its public
addresses, so the corrected format works. Likely causes of "no address known":
the iPad listed no device, so its node never ran or announced; the Mac's
running build still announced to the old host names; mDNS on iOS very likely
does not work (raw multicast without the multicast entitlement), and UDP
broadcast is off on iOS; and a connection blocker on the Mac (Little Snitch is
installed; binaries run from the repo's `target` folder could not connect
while the same binary elsewhere could) may block Fades itself. None of these
was confirmed on the devices.

**Page detail.** A device that is not connected has a folded "Why is it not
connected?" with each source's last word (each discovery server, mDNS,
broadcast, relay, with ages); Status has a folded Diagnostics with what this
device announced and where; "no address known" points to the optional address
under Advanced.

### 8.4 Same-Wi-Fi discovery on iOS through the system's Bonjour service (2026-12-08, later)

mDNS on iOS went through `mdns-sd`, which sends raw multicast on UDP 5353;
iOS allows that only with the `com.apple.developer.networking.multicast`
entitlement, which a free or personal team profile cannot have. Now:

- `crates/bep` no longer builds `mdns-sd` for iOS; its default transport
  there fails with a plain message instead (it is never used: the app always
  passes its own).
- The app's iOS transport (`sync_host/bonjour_dnssd.rs`) uses the system's
  DNS-SD service (`dns_sd.h`): it advertises `_fades-bep._tcp` with the same
  instance name (short device ID), port and TXT record (`id=<device ID>`) as
  the desktop, browses, resolves and looks up addresses, and hands each device
  to the node exactly like `mdns-sd` results (address hints for listed devices
  only). Why this interface: not deprecated, no run loop (one connection, read
  with `poll` on the node's mDNS thread), no new crate, and a refused
  permission comes back as `kDNSServiceErr_PolicyDenied`. `NSNetService` is
  deprecated in the SDK and needs a run loop; the Network framework has no
  binding in the dependency tree. The rules are pure (`sync_host/bonjour.rs`)
  and tested on every platform.
- **Local network permission off**: "Why is it not connected?" (and
  Diagnostics) say "This network (mDNS): Local network access is off for
  Fades: switch it on in Settings > Privacy & Security > Local Network."
  (`NodeEvent::LocalAccess`, folded in `sync_host::reach`). While refused,
  the transport starts again every 30 s, so switching it on is picked up.
- **Foreground only**: the node runs only while Fades is open. If iOS breaks
  the connection to the system service while the app is in the background,
  it is opened again 5 s after the app is back, and the advertisement and
  browse start over.
- Measured on the Mac only (opt-in test, the system service and `mdns-sd`
  side by side): `mdns-sd` found the system service's advertisement with port
  and addresses, and the system service found a running desktop Fades
  (`mdns-sd`) with its device ID and port. **Nothing was tried on an iPad or
  iPhone.**

### 8.5 What to sync is asked before a new device takes part (2026-12-08, later)

Accepting a request and Add device no longer list a device with the whole
library at once. The device is listed with `SyncDevice::scope_unchosen`
(saved; missing in earlier settings, so those read as chosen) and takes no
part (`SyncDevice::takes_part`: never a peer of the node, so no round and no
data either way) until the person answers "What should be synced with
<name>?": Everything (whole library), Only some parts... (the picker; saving
sets the scope and clears the mark), or Cancel (an added device is taken out;
an accepted one is taken out and its request waits again). Direction, in the
dialog too: the choice is what <name> gets from this device; <name> chooses on
its side what this device gets from it (section 6c of `fades-sync-data.md`:
a device publishes what each other one gets, the receiver applies it).
The picker and the Fades Sync questions draw on a layer above full-screen
Preferences (iPhone, iPad, the compact hub); before, they opened behind it
out of reach (shown by a headless test; the likely reason Gets could not be
changed to Only some parts there, not confirmed on a device).

### 8.6 Receiver chooses; real audio transport (2026-12-08, later)

The User's rules: nothing syncs before the choice and nothing is wiped; the
device that receives picks what comes (everything, or some playlists and
collections, which bring their tracks and audio files). Section 8.5's
direction is reversed: the question is now "What should this device get from
<name>?", and choices saved by earlier settings (`SyncDevice::question` 0)
are asked again before anything flows. Details of the data side:
section 6c of `fades-sync-data.md`.

Folders on the wire (`sync_host::shares`):

- `fades-catalog`: each device's small list of playlists and collections
  (names, counts, sizes; no track, tag or path), shared with every listed
  device that is not paused, before any choice. The picker lists the OTHER
  device's lists from it, and says "Waiting for <name> to share its list…"
  or "Not connected…" while it is missing.
- `fades-library`, `fades-settings`: only with devices whose choice is
  made. None chosen: not shared at all (an empty device list would mean
  every device).
- `fades-audio-<short id>`: on its owner a **mapped send-only** folder
  (`FolderConfig::mapped`): each name `<uid>/<file name>` is read in place
  from the track's real path; nothing is copied, nothing written, moved or
  deleted; a name leaving the map is announced as deleted. On each device
  that takes from it, a **receive-only** folder with `keep_deleted` (a
  deletion the owner announces is never applied) and ignore rules
  `!/<uid>` for the wanted tracks and those already there, then `*`.

Space and progress: a receive folder opens only when the owner's index for
it has arrived (`SyncEngine::peer_progress`) and `SyncEngine::needed`
with the open rules (files and bytes not here yet) fits the free space with
512 MiB to spare; else it stays closed with a plain reason on the page.
`SyncEngine::local_files` and `needed` give the "Receiving audio from
<name>: 12 of 40" line. A file broken off keeps its partial copy, whose blocks
the engine's puller reuses later (not tested for the audio folders). An
arrived file is linked to its stand-in row by its uid.

Two bugs found by the loopback test and fixed:

- **Lost first index of a newly shared folder** (`sync_session.rs`). When
  both sides add a folder while connected, the index the peer sends at once
  could arrive before this session had taken the folder up (the session read
  the next message before looking at the changed folders), and was dropped;
  the peer then thought it sent, and the folder stayed empty. The session
  now sends its new cluster config, then takes the folders up, before it
  reads the next message (`PeerConnection::refresh_cluster_config` is
  called first, so the peer always hears of a folder before its index).
- **The audio recheck never ran** (`sync_host::plan_audio`): the 2 s
  progress refresh reset the timer of the 15 s recheck, so a receive folder
  waiting for the owner's index never opened. The two have their own
  timestamps now.

Tested: `shares` and `audio` unit tests, and a loopback test of two real
hosts on 127.0.0.1 (`an_empty_device_gets_only_the_picked_lists_their_tracks_and_audio`:
A has 3 playlists and 2 collections, B is empty and picks 2 playlists, and
gets only those 2 lists, their 3 tracks and their 3 audio files, linked to
their rows; A's files untouched; about 20 s). **Not verified:** between real
devices, over the internet or a relay, a large library (the first scan
hashes every offered file), iOS in the background (it runs in the
foreground only).

The page will be rebuilt like Syncthing's (the User, 2026-12-08), with ONE
"what to sync" choice for this device applied to every other device, its
Music item None (records, no audio) / All / Some (picked from the other
devices' merged lists). The data layer has it (`SyncSettings::music`,
`with_music`, `inherit` for devices added later, `SyncHost::peers_catalog`);
the page uses it since section 8.7.

### 8.7 The page rebuilt like Syncthing's; one choice, one gate (2026-12-08, later)

The Fades Sync page (`prefs/fades_sync*.rs`) now reads top to bottom: the
banner (where things stand, Sync now / Start syncing), This device, Devices
(request cards with Accept / Reject, one card per device, + Add device and
its one dialog: the ID alone), What to sync (one receiver-side list for every
device, Music None / All / Some with the other devices' merged lists inline)
and one folded Diagnostics (a log, the facts, the network switches, the
rejected devices). The per-device "gets" select, its picker and the
per-device question are gone (`SyncDevice::question`, `scope_unchosen`,
`with_added`, `unchosen` removed). Layout: `docs/design.md`.

**The gate is one state:** `SyncSettings::chosen()` = `music.is_some()`.
A device takes part (`takes_part`) only when chosen and not paused; before
that only `fades-catalog` is shared, nothing else, nothing is removed. The
choice being made lives in the page (`scope_edit::Picker::draft`) until
Start syncing saves it with `with_music`. Settings from earlier versions
have no `music` (the removed per-device fields are ignored on reading), so
they read as **not chosen**: nothing flows until the person chooses again.
After the start a change applies at once; a smaller one that leaves lists
out asks Keep / Remove / Remove with audio first (`scope_edit::plan_music`,
`applied`). A request to connect is a card while the page shows
(`SyncHost::page_shows`), else the question over the app; never accepted
by itself.

**The log** (`sync_host::logbook`): a ring of 500 lines "HH:MM:SS  text",
a repeat of the last line counted ("(x3)"), fed from node events (not
dialling), rounds, folder errors, audio progress (once per change) and what
the person did on the page; device IDs shortened, never keys or tokens.

Tested headless (`prefs::fades_sync_tests`, through egui's accessibility
tree, at 390 and 1600 points wide): banner states, Start syncing off until
Music is chosen and the only thing that saves it, Music None / Some with
the "Connect a device first" and "Waiting for <name> to share its list"
states and an inline tick, a smaller choice asking first, the Add dialog
(Enter adds, Escape closes, empty Enter does nothing), a request card's
Accept. **Not verified:** how it looks (no window was opened), on a real
iPhone or iPad.

### 8.8 First real-network run (2026-12-08, later)

The engine and the library records ran between two Raspberry Pis at two
sites, against Syncthing 2.2.0, the public discovery servers and the public
relay pool. Three bugs came out and are fixed with tests: the certificate
must be issued for the name `syncthing` (identities made earlier cannot
reach Syncthing), an empty file travels as one empty block, and changed
state is saved within `save_gap` so a hard kill does not turn a just
received file into a local change. Fades nodes converged in one round
(5 to 14 s with 10 s rounds), a wiped device joined without deleting
anything, a node in the middle relayed edits, and two nodes synced through
the public relays. Results, timings and what is still open:
[fades-bep.md](fades-bep.md), "Verified on real network 2026-12-08". The
headless tools used are `crates/bep/examples/sync_peer.rs` and
`crates/syncdata/examples/lib_peer.rs`.
