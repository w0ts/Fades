# `fades-bep`: back up to a compatible sync device and restore

Crate `crates/bep` (package `fades-bep`). A client for the Block Exchange
Protocol (BEP), written from the public specification, that lets Fades send a
snapshot folder to a device running a compatible program (for example a NAS
with Syncthing 2.x or 1.x) and fetch it back. Plan and reasoning:
[fades-sync-bep-plan.md](fades-sync-bep-plan.md).

Status: built and tested against in-process peers, fakes and loopback. The
sync node and engine were **verified on a real network on 2026-12-08**
against Syncthing 2.2.0 (linux arm64), the public discovery servers and the
public relay pool; three protocol bugs were found there and fixed (section
"Verified on real network 2026-12-08"). The one-shot NAS backup/restore
(`run_backup`, `run_restore`) has still never run against the real program.
See also "Not verified".

Two uses: the NAS backup/restore functions (`run_backup`, `run_restore`,
dial-out only) and the **sync node** (`Node`, section "Sync node" below):
Fades Sync between the user's own devices, by device ID, over the internet.
Bonjour is for Fades Share (other people) only, never for sync.

The name "Syncthing" appears here only to say what the other side is; no
identifier, crate, feature or UI name uses it.

## What is implemented

| Part | State |
|---|---|
| Device ID | Text form (base32, 4 groups of 13 plus a Luhn mod 32 check character, 8 groups of 7 with dashes), tested with the specification's example. The parser accepts what the program accepts: any case, dashes and spaces, the look-alike digits 0, 1, 8, the older 52-character form. |
| Identity | One self-signed ECDSA P-256 certificate and key in a private file (`Identity::load_or_create`); the device ID is the SHA-256 of the certificate. A damaged file is an error, never replaced. |
| Connection | TCP, **dial-out only** to a typed `host:port` (port defaults to 22000). TLS 1.3 only, ALPN `bep/1.0` required, the peer certificate must hash to the configured device ID (a wrong device gives `WrongDevice` with both IDs, and is not retried). |
| Greeting and framing | Hello (magic `0x2EA7D90B`, with `num_connections` and `timestamp`), header and message framing, every length capped before allocating (message 20 MiB, header 1 KiB, hello 32 KiB), LZ4 bodies are read (expanded size capped), plain bodies are written. Ping when nothing was sent for 90 s, drop after 300 s of silence, Close with a reason. |
| Messages | ClusterConfig, Index, IndexUpdate, Request, Response, DownloadProgress (read and ignored), Ping, Close; unknown fields are skipped. |
| Send-only folder (backup) | Scan a directory: NFC names, 128 KiB blocks growing to 16 MiB by the specification's table, SHA-256 per block, version vector `{this device: modification time in ns}` (grows when a file changes, no state file), Index then IndexUpdate batches of 500. Requests are answered from our own index with verified reads: size, modification time and block hash must still match, else `INVALID_FILE`; a request name is only a key into the index and is never turned into a path. The run ends when the other side's own index shows every file ("complete"), or, if it never says so, after a quiet `settle` time (not "complete"). |
| Receive-only folder (restore) | Announces the folder as receive-only, takes the other side's index, checks every entry (name, block list, sizes, block-list hash), asks for blocks in a window of 16 (at most 32 MiB in flight), verifies each block against the index hash (asks again up to three times), writes `name.part`, syncs, sets the modification time, renames into place. A `.part` left by a cut transfer is resumed block by block (blocks are re-hashed, not trusted); a finished file that already matches is not fetched again. Reconnects resume. |
| Sync node | `Node`/`run_sync_node`: listens (port 22000 by default), dials a table of peers, accepts only table devices, one connection per peer, one `ClusterConfig` each way, reconnect with backoff. See "Sync node". |
| Global discovery (opt-in) | Discovery v3 client: announce, lookup, behind `DiscoveryTransport`. Real transport: a small HTTPS client (`HttpsTransport`). |
| Relay client (opt-in) | Relay protocol v1: join a relay, accept invitations, request a session, join it, TLS over the relayed socket; behind `RelayTransport`. |
| NAT traversal (on by default with a peer) | UPnP IGD, NAT-PMP and PCP port mapping of the listen port, behind `Gateway`/`GatewayFinder`; lease renewal, removal on stop, the external address is announced. |
| Relay pool (on by default with a peer) | The relay list is fetched and the fastest relays are picked, behind `PoolTransport`/`RelayProber`. |
| Local discovery | UDP 21027 broadcast and multicast announcements (desktop only) and mDNS/DNS-SD (all platforms: `mdns-sd` on desktops, the system's DNS-SD service on iOS), both only feeding addresses of devices already in the peer table. |
| IPv6, upgrade | Dual-stack listener, dual-stack dialling, LAN before WAN before relay, a relayed connection is upgraded to a direct one. |
| Runtime changes | `add_peer`, `remove_peer`, `set_folders`, `add_folder`, `remove_folder` on a running node. |
| Sync engine | `engine::SyncEngine`: scanning, delta indexes, version vectors, conflicts, pull pipeline, folder types, ignore patterns, persistence. See "Sync engine". |
| Run control | `run_backup`, `run_restore`, `run`: blocking, one thread, reconnect with backoff (2 s doubling to 60 s, 5 attempts by default; only network-shaped errors are retried), stop flag checked every 100 ms, status events in plain words. |
| Hostile-input handling | See "Security notes". |

## What is NOT implemented

- QUIC, and more than one connection per device.
- The backup and restore functions (`run_backup`, `run_restore`) are still the
  one-shot, single-folder code in `backup.rs` and `restore.rs`. They share
  primitives with the engine (`blocks.rs`: item planning, verified reads,
  `.part` handling, block checks) but are **not** run on top of
  `SyncEngine`: they are client-initiated, blocking, with their own retry loop
  and report, and their tests pin that behaviour. Lifting them onto the engine
  (backup = send-only, restore = receive-only) is left undone.
- Symbolic links (never sent, never created), permissions (announced as
  "no permissions"), extended attributes, ownership.
- Encrypted folders, introducers, folder pausing (a paused folder is treated
  like any other), weak-hash block reuse (reuse is by SHA-256 block hash
  only, from any file of the same folder; the rolling weak hash is not
  computed).
- Peer requests for ranges that are not whole index blocks: answered with an
  error code.
- Ignore patterns are minimal (see "Sync engine").

## How the app calls it

```rust
use fades_bep::{CancelToken, Config, DeviceId, Identity, Mode};

// Once: the device identity, in a private file in the app's data folder.
let identity = Identity::load_or_create(&data_dir.join("bep-identity"))?;
let shown_to_the_user = identity.device_id().to_string(); // "Add this device ID on the NAS"

// Settings page: the NAS ID the user typed (typo-tolerant) and the address.
let nas_id: DeviceId = typed_text.parse()?;            // ParseDeviceIdError has plain messages
let mut config = Config::new(identity, "nas.local:22000", nas_id,
                             "fades-<device>", &snapshot_root, Mode::Backup);
config.folder_label = "Fades backup".into();
config.device_name = "My Mac".into();

// "Back up to NAS": on a worker thread; `cancel.cancel()` from the UI.
let cancel = CancelToken::new();
let report = fades_bep::run_backup(&config, &cancel, &mut |event| {
    status_line.send(event.message());                    // or match on `Event`
})?;
// report.complete, report.bytes_transferred, report.skipped, report.attempts

// "Restore from NAS": Mode::Restore, an empty directory (or a partly restored one).
config.mode = Mode::Restore; config.dir = restore_dir;
let report = fades_bep::run_restore(&config, &cancel, &mut |e| status_line.send(e.message()))?;
// report.complete == false: look at report.failed and report.skipped.
```

Notes for the integration:

- The directory given to `Mode::Backup` is the snapshot root (the other agent's
  folder writer). Write the manifest LAST, so an index of a half-written
  snapshot is never complete; the crate sends exactly what is on disk when the
  run starts. An empty directory is refused.
- One subfolder per device is the app's rule: use a folder ID that carries the
  device, or put the device's files in a subdirectory of the folder.
- Errors are `fades_bep::Error`; its `Display` is a plain sentence, and
  `FolderNotShared` / `WrongDevice` / `Closed` carry what the user must do on
  the NAS. `Event::message()` gives status lines; there are no UI types.
- Restore always verifies blocks against the index, but the index comes from
  the other side: after `run_restore` the app must verify its own manifest
  hashes (the plan's section 4) before importing anything.
- The iPad only works while Fades is open: nothing here keeps a connection in
  the background. A cut connection resumes at the next run.
- Credit line for `NOTICE` (a shared file, not edited here): "Interoperates
  with Syncthing (MPL-2.0) using the public Block Exchange Protocol; the
  protocol specification is licensed CC BY 4.0."

## Sync node: Fades Sync between the user's own devices

```rust
use std::sync::Arc;
use fades_bep::{CancelToken, DiscoveryConfig, IdleHandler, NodeConfig, Peer, RelayConfig, RelayServer, SharedFolder, run_sync_node};

let identity = Identity::load_or_create(&data_dir.join("bep-identity"))?;
let other: DeviceId = typed_text.parse()?;                       // the other device's ID
let mut config = NodeConfig::new(identity, "My Mac", vec![Peer::new(other, "iPad")]);
config.folders = vec![SharedFolder::new("fades-library", "Fades library")];
// listen_port is Some(22000) by default; Some(0) lets the system pick; None: do not listen.
// NodeConfig::new turns global discovery, the relay pool, NAT traversal and
// mDNS on (UDP local discovery too, except on iOS). Each is an Option: set it
// to None to switch it off. `NodeConfig::lan_only` has them all off.
config.discovery = None;                                         // example: switch global discovery off
config.relay = Some(RelayConfig::new(vec![RelayServer::parse("relay://host:22067/?id=...")?]));  // fixed relays
let cancel = CancelToken::new();
run_sync_node(config, Arc::new(MyHandler), &cancel, &mut |event| status.send(event.message()))?;
// or: let node = Node::start(config, handler)?; node.events(); node.connected_peers(); node.stop();
```

- **Peer table** (`Peer { device_id, name, addresses }`). Addresses: `host`,
  `host:port`, `tcp://host:port`, `relay://host:port/?id=...`, or `dynamic`;
  none or `dynamic` means "ask discovery" (only when it is switched on; with it
  off such a peer is reported as "no address known"). The table can change
  while running (`Node::add_peer` / `remove_peer`); a removed peer's
  connection is dropped and its device is rejected from then on.
- **Connections.** One listener thread (non-blocking accept), one dialer thread
  per peer, one thread per live connection. Mutual TLS 1.3, ALPN `bep/1.0`;
  an incoming device whose certificate hash is not in the table gets a
  greeting without our device name, its greeting is read, and the connection
  is closed with `NOT_ACCEPTED` before any cluster config, index or data
  (`NodeEvent::PendingDevice { device, name, address }`, the name cleaned and
  cut to 64 characters; the app turns it into an Accept / Reject / Ignore
  question; the same holds for a device met through a relay invitation); a dialled device must
  hash to the table's ID (`WrongDevice`). At most 64 handshakes at once.
  Greeting, then **one `ClusterConfig` each way**: ours lists
  `NodeConfig::folders` (with each folder's `index_id` and `max_sequence`); the
  peer's is given to the handler. Reconnect: backoff from `Tuning::backoff_start`
  doubling to `backoff_max`, forever, until `stop`.
- **One connection per peer.** If two devices dial each other at the same
  moment, the connection dialled by the device with the lower device ID is
  kept on both sides (same rule at both ends, no coordination); with equal
  standing a new connection replaces a stale one. Tested.
- **Handler.** `ConnectionHandler::handle(&self, &mut PeerConnection)` runs on
  the connection's thread after the cluster configs: `peer()`, `route()`,
  `remote_name()`, `remote_cluster_config()`, `send(&Message)`,
  `recv(wait)` (pings and the silence timeout are handled; a `Close` from the
  peer, a stop and a dead link come back as errors), `is_stopping()`. Return
  `Ok` to close politely, `Err` to be reconnected. `IdleHandler` just waits.
- **Events** (`NodeEvent::message()` for status lines): `Listening`,
  `Dialing`, `DialFailed` (with the retry delay), `Connected` (name, route:
  direct or relay, incoming or not), `Disconnected`, `PendingDevice`,
  `DiscoveryAnnounced`, `DiscoveryFailed`, `LookedUp` (per lookup server:
  the addresses it gave for a peer, empty for "not known"), `RelayJoined`,
  `RelayLost`, `Error`. A peer with nothing to dial fails with `NO_ADDRESS`
  plus which sources were asked.

### Defaults (the User's decision, 2026-12-08)

`NodeConfig::new` turns on global discovery, the relay pool, NAT traversal, mDNS
and (not on iOS) UDP local discovery. **A node with no peers and
`discoverable: false` (the default of `new` and `lan_only`) contacts nothing
at all**: no announce, no port mapping, no pool fetch, no multicast, no
listening for announcements (tested with fakes that count calls). The features
start when the first peer is added, or at once with `discoverable: true` (the
app sets it from "Let other devices find this one"), so that a device that
does not know us yet can find us and ask. Each can be switched off by setting its
`NodeConfig` field to `None` (`ipv6` is a bool).

### Discovery

`DiscoveryConfig { servers, announce, lookup, transport }`. Servers are
`https://host[:port]/v2/` with optional `id=<server device ID>` (certificate
pinned to that ID; without it the normal chain check against the bundled
`webpki-roots`), `noannounce` (lookup only) and `nolookup` (announce only).
`DiscoveryConfig::public()` uses `DEFAULT_DISCOVERY_SERVERS`, the three
defaults of Syncthing's `lib/config/config.go` on main:
`https://discovery-lookup.syncthing.net/v2/?noannounce`,
`https://discovery-announce-v4.syncthing.net/v2/?nolookup` and
`https://discovery-announce-v6.syncthing.net/v2/?nolookup`. Announcements go
only to announce servers, lookups only to lookup servers. With
`NodeConfig::new` they are contacted once the node has a peer or is
discoverable. The by-hand check `cargo run -p fades-bep --example
discovery_check -- lookup <identity file>` / `-- selftest` contacts them on
purpose (never run by the tests).

- **Announce** (v3): HTTPS POST of `{"addresses":[...]}` to the server URL with
  our device certificate as the TLS client certificate (that is the proof of
  the device ID: the ID is not in the body). We announce `tcp://:<port>` (the
  server replaces the empty host with the address it saw) and, once joined, our
  relay URL. Any 2xx means success, with `Reannounce-After` seconds until the next
  announcement (clamped 5 s to 24 h, default 30 min); 429 and other errors are
  reported and retried after 60 s; a changed address list is announced at
  once. 403 means the server saw no certificate.
- **Lookup**: HTTPS GET `?device=<ID>`; 200 gives the same JSON, 404 is "not
  known" (empty list), 429 is an error. Done on every dial round of a peer
  with no typed address (the dial backoff bounds the rate). The addresses may
  be `tcp://` or `relay://`; `quic://` is ignored.
- `DiscoveryTransport` (announce, lookup) is the only network seam: tests use
  an in-memory fake; `HttpsTransport` is the real one, a tiny HTTP/1.1 client
  (one request per connection, `Connection: close`, content-length or chunked
  bodies, 1 MiB cap) over `tls::client_stream`.

### Relays

`RelayConfig { servers, listen, transport }`, `RelayServer::parse("relay://host:port/?id=...")`.

- **Being reached** (`listen: true`): a permanent connection to the first
  reachable relay (JoinRelayRequest), Pong for Ping, Ping every 45 s, drop
  after 150 s of silence, rotate to the next server and back off on failure.
  An invitation names the peer; unknown devices are rejected; otherwise we
  join the session (JoinSessionRequest on a plain TCP connection to the
  invitation address, zeros meaning the relay's own address) and run the TLS
  **server** side when `ServerSocket` is set, the client side otherwise, then
  the normal BEP hello and cluster config over it. The device ID check is the
  same as for direct connections, so the relay sees only ciphertext.
- **Reaching** a peer whose address is `relay://...` (typed or discovered):
  ConnectRequest with the peer's 32-byte ID, take the invitation, join the
  session, TLS by the flag. Needs `NodeConfig::relay` (otherwise relay
  addresses are ignored).
- **Pool.** `RelayConfig::public()` carries a `RelayPool`: the list is fetched
  from the public pool endpoint (`PoolTransport`), a sample is probed in
  parallel with a TCP connect (`RelayProber`), and the fastest few (3) are
  joined. UNVERIFIED: the endpoint and its JSON (see below).
- `RelayTransport` is the seam: `protocol_connection` (real: TLS, ALPN
  `bep-relay`, our certificate, pinned relay ID if given else any certificate)
  and `session_connection` (plain TCP). The tests run a complete fake relay
  server in-process over loopback (it speaks the real message format).

### NAT traversal

`NatConfig { lease, timeout, finder }`. The default finder asks the default
gateway (read from `/proc/net/route` or `route -n get default`) for PCP
(RFC 6887), then NAT-PMP (RFC 6886, UDP 5351), then UPnP IGD (SSDP search,
SOAP `AddPortMapping` / `DeletePortMapping` / `GetExternalIPAddress`, plain
HTTP, only to private or loopback addresses). The first protocol that maps
wins. The mapping is renewed at half its lease and removed when the node
stops. The external address is announced to discovery as `tcp://<ip>:<port>`
(`NodeEvent::PortMapped` / `PortMapFailed`; `Node::mapped_address`). Tests use
loopback fake routers for each protocol and an in-process `Gateway` fake.

### Local discovery

- **UDP 21027** (`local_discovery`; desktop only, `available()` is false on
  iOS): a datagram with magic `0x2EA7D90B` and a protobuf `Announce`
  (`id`, `addresses`, `instance_id`), IPv4 broadcast and IPv6 multicast
  `ff12::8384`, every 30 s, with `SO_REUSEADDR`/`SO_REUSEPORT` so it can share
  the port with another program. A real Syncthing on a NAS speaks only this.
- **mDNS / DNS-SD** (`mdns`, all platforms): service `_fades-bep._tcp.local.`,
  instance name the short device ID, the listen port, and `id=<device ID>` in
  the TXT record. Why this name: not `_fades-share._tcp` (Fades Share, other
  people, untouched) and not `_fades-sync._tcp` (already used by
  `crates/wifisync`), so the three never see each other's records. On
  desktops the transport is the workspace's `mdns-sd` (`SystemMdns`). On iOS
  `mdns-sd` is not even built into this crate: it sends raw multicast on UDP
  5353, which iOS allows only with the `com.apple.developer.networking.multicast`
  entitlement the app does not have. There the app passes its own
  `MdnsTransport` (`crates/app/src/sync_host/bonjour_dnssd.rs`) that goes
  through the system's DNS-SD service (`dns_sd.h`: register, browse, resolve,
  address lookup on one shared connection, read with `poll` on the node's mDNS
  thread, so no run loop), which needs only `NSBonjourServices` and the local
  network permission. Chosen over `NSNetService` (deprecated in the SDK, needs
  a run loop) and the Network framework (no binding in the dependency tree).
  A session may say the system refuses the local network
  (`MdnsSession::denied`, from `kDNSServiceErr_PolicyDenied`); the node tells
  it once as `NodeEvent::LocalAccess { how: "mDNS", denied }`, and again when it
  is allowed. The iOS session opens its connection again 5 s after it breaks
  (as after iOS suspended the app) and every 30 s while access is refused.
- Both only add addresses for devices **already in the peer table** (never a
  new device because it advertised), mark them preferred (LAN first), and expire
  them. The iOS transport looks a device that is still advertised up again
  every 3 minutes, well inside the 10 minute hint lifetime. Both sit behind
  traits (`LocalTransport`, `MdnsTransport`) with in-process fakes; the iOS
  transport's rules (`sync_host/bonjour.rs`: TXT record, socket addresses,
  which operations to start and stop, refusal) are pure and tested on every
  platform. One opt-in test (`--ignored`, macOS) uses the real local network.

### IPv6, address order, upgrade

The listener is dual-stack (`only_v6(false)`, with a plain IPv4 probe so a busy
port is a clear error on every OS). Dialling resolves all addresses, orders
them LAN, then WAN, then relay (stable inside a class) and tries IPv6 and IPv4
interleaved with a 250 ms stagger. While a connection is relayed, a dialler
retries direct addresses every `Tuning::upgrade_interval` (60 s); a direct
connection replaces the relayed one (`NodeEvent::Upgraded`).

### Runtime changes

`Node::add_peer`, `remove_peer`, `peers`, `set_folders`, `add_folder`,
`remove_folder`, `device_id`, `mapped_address`. A generation counter wakes
the dialers; connected peers get a fresh `ClusterConfig` when the folder list
changes (`ConnectionHandler::folders_for` / `generation`).

### Sync engine (`engine::SyncEngine`)

```rust
use fades_bep::engine::{ConflictCopyResolver, EngineConfig, SyncEngine};
use fades_bep::folder::FolderConfig;
use fades_bep::state::FileState;
let engine = SyncEngine::new(identity.device_id(), Arc::new(FileState::new(state_dir)),
                             Arc::new(ConflictCopyResolver),
                             EngineConfig::new("My Mac").on_event(|e| status.send(e.message())));
engine.add_folder(FolderConfig::new("fades-library", &library_dir))?;
let node = Node::start(config, engine.clone())?;       // the engine is the ConnectionHandler
```

- **Folders**: `FolderConfig { id, label, path, kind (SendReceive, SendOnly,
  ReceiveOnly), ignore, devices, marker, stateless_versions }`. Add, remove,
  `status`, `rescan`, `flush`, `peer_progress` work while running.
- **Scanning**: a background thread (every `rescan_interval`, 60 s) and
  `rescan`. A file whose size and modification time match the index is not
  read; otherwise it is hashed (SHA-256 blocks, 128 KiB to 16 MiB table). A
  content change bumps our counter in the version vector (`max(counter+1,
  unix seconds)`); a time-only change updates the record. Vanished names become
  tombstones. The `.stfolder` marker: if it is gone while the index holds
  files the scan refuses (an unmounted disk), deleting nothing.
- **Indexes**: Index then IndexUpdate batches (about 4 MiB or 500 files), a
  delta on reconnect from the peer's `index_id` and `max_sequence`, a full
  resend when the ID changed. Received entries are name-checked and capped
  (2 million), an update that does not follow the last sequence resets the
  peer's view.
- **Version vectors and conflicts**: `vector::compare` gives Equal, Greater,
  Lesser or Concurrent. A concurrent pair with the same size and block hash is
  adopted (vectors merged). Otherwise the caller's `ConflictResolver` decides:
  `KeepLocal`, `TakeRemote`, `KeepBoth` (a copy named
  `name.sync-conflict-YYYYMMDD-HHMMSS-<id>.ext`, then the remote is taken),
  `Merged(bytes)`, or `Defer` (leave it to the other device; not asked again
  until the remote version changes). A change beats a deletion. A
  receive-only folder always takes the peer's state.
- **Pulling**: a request window (16 blocks, 32 MiB in flight, 8 files at a
  time), every block verified against the index, `name.part` resumed block by
  block, blocks found elsewhere in the folder with the same hash are copied,
  fsync, modification time, atomic rename. A failed file is retried after
  `retry_after`. Names being written are claimed so the scanner does not index
  half-files and two connections do not write the same name. Directory deletes
  wait until their files are gone.
- **Serving**: requests are answered from our own index with verified reads
  (`INVALID_FILE` and a rescan when the file moved under the index); ignored
  or unshared folders and deleted files answer `NO_SUCH_FILE`.
- **Compression**: index messages are LZ4 in both directions when the peer's
  `ClusterConfig` allows it; `EngineConfig::compress_data` asks for data
  blocks to be compressed too.
- **Ignore patterns** (`ignore`): `#` and `//` comments, `*` and `?` (not
  across `/`), a trailing `/` for directories only, a leading `/` to anchor, a
  pattern without `/` matches at any depth, `!` to re-include (first match
  wins). No `**`, no `(?i)`, no `#include`. Ignored paths are neither
  scanned, announced, fetched nor served.
- **Persistence** (`state::StateStore`, `FileState`, `MemoryState`): per folder
  our `index_id`, our records with their sequences, and for each peer its
  `index_id`, highest sequence taken and its records, written atomically at
  most every `save_gap` and at the end of each connection. A damaged file is an
  error, never silently replaced.
- **Events** (`SyncEvent::message()`): `Scanned`, `FolderError`, `Pulled`,
  `Removed`, `PullFailed`, `Skipped`, `Conflict`, `UpToDate`.

Public additions for the app: `engine` (`SyncEngine`, `EngineConfig`,
`ConflictResolver`, `ConflictCopyResolver`, `Resolution`, `Conflict`,
`FileMeta`, `SyncEvent`, `FolderStatus`), `folder::FolderConfig`, `state`,
`ignore`, `vector`, `NodeConfig::{ipv6, nat, local_discovery, mdns}`,
`NatConfig`, `Gateway`/`GatewayFinder`, `RelayPool`, `LocalDiscoveryConfig`,
`MdnsConfig`, the `Node` methods above and the new `NodeEvent`s (`PortMapped`,
`PortMapFailed`, `FoundLocally`, `LocalAccess`, `Upgraded`).

## Security notes: what a hostile NAS can and cannot do

Cannot:

- Make this side write outside the target directory: names with `..`, a
  leading `/`, backslashes, control characters, a drive prefix, empty parts,
  non-NFC text, over-long names, bookkeeping names and `*.part` are refused;
  non-UTF-8 names fail the whole message (protobuf strings); names that differ
  only in case are refused after the first; existing links in the target are
  never followed (each component is checked before use) and none is created.
- Make this side read outside the snapshot: request names are only looked up
  in our own index; paths come from our own scan; links are re-checked.
- Feed bad data into a file: every block is checked against its hash from the
  index; sizes, offsets, block sizes and the block-list hash of each entry are
  checked for consistency before any request.
- Exhaust memory with a frame: all lengths are capped before allocating, and
  LZ4 may not expand past the cap. The index is limited to 2 million entries,
  and a restore refuses an index larger than `Tuning::max_restore_bytes`.
- Impersonate the configured device: the certificate hash must equal the ID.

Can:

- Return a self-consistent but wrong set of files (the hash in the index is
  the NAS's own claim): hence the manifest check in the app.
- Fill the target disk up to `max_restore_bytes` (default 1 TiB: lower it).
- Hold the connection open and send nothing: bounded by the receive timeout.
- Learn that this device exists, its name and its file names (the protocol
  sends them).

A race with a local attacker who changes the target directory between the
link check and the write is not defended against.

## Licence and credit

GPL-3.0-or-later like the workspace. The message definitions are written by
hand from the public specification (field numbers are the wire format); no
file of the official program or of any MPL-licensed project is in the tree.
The specification text is licensed CC BY 4.0
(`https://docs.syncthing.net/specs/bep-v1.html`); nothing is copied from it,
and the credit above is given anyway.

Dependencies added to the workspace (all permissive; no `deny.toml` or
`cargo deny` step exists in the repository, so nothing there could be run):

| Crate | Licence | Use |
|---|---|---|
| `prost`, `prost-derive` 0.14 | Apache-2.0 | message structs, by derive, no `protoc` and no build script |
| `lz4_flex` 0.11 (safe features only) | MIT | reading and (tests) writing LZ4 blocks |
| `unicode-normalization` 0.1 | MIT OR Apache-2.0 (with Unicode data licence) | NFC check and conversion |
| `webpki-roots` 1 (already in the lock file through `ureq`) | CDLA-Permissive-2.0 (data) | public roots for discovery servers without a pinned ID; licence to be confirmed by the maintainer, no `cargo deny` here |
| `serde_json` (already in the lock file, was dev-only) | MIT OR Apache-2.0 | the discovery JSON |
| `bytes`, `itertools`, `either`, `anyhow` (through prost) | MIT / Apache-2.0 | |
| `socket2` 0.5 (features `all`; already in the lock file) | MIT OR Apache-2.0 | UDP 21027 with address reuse, dual-stack listener |
| `mdns-sd` 0.22 (already in the lock file through `crates/wifisync`) | MIT OR Apache-2.0 | mDNS / DNS-SD advertise and browse |
| dev only: `tempfile`, `serde_json` | MIT OR Apache-2.0 | tests |

Already in the lock file and reused: `rustls` (ring), `rcgen`, `sha2`, `rand`,
`base64`, `thiserror`. No async runtime: a run is one thread and the socket is
read with 100 ms timeouts, like `crates/wifisync`.

## Tests

`cargo test -p fades-bep`: unit tests plus an in-process test peer on
loopback (`src/tests/peer.rs`, with its own framing). Covers: device ID,
framing and LZ4 (including a hand-built block and a decompression bomb),
random-input tests of the reader and of the name checks, hello and ALPN, TLS
1.2 refused, wrong device ID refused, oversize frame refused, backup of a
multi-file tree (empty file, multi-block file, nested directories), unchanged
re-run sends nothing, one changed block sends one block, a file changed
during the run is never sent wrong, hostile requests, cut connection and
reconnect, cancellation (also while backing off), ping and silence timeout,
folder not shared, close reason, restore into a fresh directory, resume of a
partial file, corrupt blocks, hostile names, inconsistent entries, links in
the target, size limit, empty offer.

Network additions (all in-process): peer table and listening on loopback; dial
by address; unknown device rejected; wrong ID refused by the dialler; two
nodes dialling each other keep one stable connection (same one at both ends);
a dropped connection is dialled again; port in use is a clear error; stop
returns promptly with live connections; a node with no peers contacts nothing, the constructor turns the internet features on; discovery
through an in-memory fake (a peer without an address is found; a throttled
announcement is reported, not fatal); the real HTTPS transport against a
loopback TLS server that checks the announcing certificate, pins the server ID
and refuses a wrong one; relay wire codec (round trips, hostile bodies,
2000 random bodies); a complete fake relay: a device that cannot be dialled
holds a relay, announces it through the fake discovery, and is reached by
another through the relay with TLS end to end; relay addresses ignored when the
switch is off; "not found" from a relay is a plain failure. **Never run
against the real network, a real discovery server, a real relay or a real
Syncthing.** The real relay TLS transport (`TlsRelayTransport`) compiles and
shares its TLS code with the tested HTTPS client, but no test connects it.

Features added in the completion pass (all in-process: loopback fake routers,
fake gateway, fake pool, fake local transports, fake mDNS, a fake relay):
NAT-PMP, PCP and UPnP codecs and sessions; a silent router times out; a mapped
port is announced, renewed and removed on stop; a refusing router is reported;
broadcast and mDNS discovery add addresses only for known devices; a pool relay
is joined; add and remove peers and folders at runtime; an IPv6 listener; a
relayed connection upgrades to direct. Engine tests (`src/tests/engine_tests.rs`,
two engines over two nodes on loopback): two-way sync of files, nested and empty
directories, later changes, deletes as tombstones, the four conflict
resolutions, send-only against receive-only, ignore patterns, a `.part` resumed
with wrong tail bytes, data changed behind the index refused then fixed, a
missing marker refusing the scan, the index surviving a restart through
`FileState` with only the new file fetched afterwards, compressed data both
ways, an unshared folder not synced.

## Interop with the official program

`crates/bep/tests/interop.rs` (all `#[ignore]`) and
[`crates/bep/scripts/interop.md`](../crates/bep/scripts/interop.md), which
tells the user how to download and verify the binary and run them. Set
`FADES_BEP_SYNCTHING` to its path. **Not run.**

## Verified on real network 2026-12-08

Hosts: two Raspberry Pis (Linux arm64) at two sites joined by a routed link
(RTT 15 to 37 ms, mean 20 ms). Fades side: `crates/bep/examples/sync_peer.rs`
(engine) and `crates/syncdata/examples/lib_peer.rs` (Fades Sync library
records), cross-built for `aarch64-unknown-linux-musl`. Other side: the
official Syncthing 2.2.0 release binary (checksum checked against the
release's `sha256sum.txt.asc`; its signature was not checked), with a
separate home, a throwaway identity and other ports. Synthetic data only.
Both sites refuse inbound connections from the internet, so direct
connections used the routed link; the public relays were used for one run.

**Bugs found and fixed** (each with a regression test):

1. **Certificate name.** Syncthing checks that the peer certificate is
   issued for the name `syncthing` and refused ours ("x509: certificate is
   valid for fades, not syncthing"). New identities now use that name
   (`identity::CERT_NAME`; test
   `the_certificate_is_issued_for_the_name_the_other_program_checks`).
   **Identity files made before this fix keep the old name**: they still
   talk to other Fades devices but never to Syncthing; making a new identity
   changes the device ID.
2. **Empty files.** Syncthing closed the connection with "protocol error on
   index ...: file with empty block list". An empty file is now sent as one
   block of size 0 with the SHA-256 of nothing, that form is accepted on
   receipt, and a request for that block is answered with no bytes
   (Syncthing did not ask for it; our own test receiver does)
   (`scan::complete_empty_file`, `scan::asks_for_empty_block`; tests
   `an_empty_file_travels_as_one_empty_block_both_ways` and request 11 of
   `hostile_requests_get_error_codes_and_never_a_file_outside`).
3. **Lost record after a hard kill.** A file received about 3 s before the
   process was killed had no saved record; after the restart the scan saw it
   as a new local change, it conflicted with Syncthing's deletion, was kept,
   and came back on Syncthing too. Changed folder state is now saved within
   `save_gap` on every scanner tick, not only after a scan or at the end of a
   connection, and a file found on disk without a record that matches what a
   peer announced (same size and block hash) takes that peer's version
   instead of a new one (tests in `src/tests/crash_tests.rs`).

**Verified against Syncthing 2.2.0** (Fades on one Pi, Syncthing on the
other):

- Global discovery both ways: Fades announced to both announce servers and
  its lookup found Syncthing's addresses; Syncthing's lookup found ours.
- One-sided accept both ways: Fades added Syncthing, which listed Fades as a
  pending device; Syncthing added Fades, which got a `PendingDevice` event,
  accepted it and connected.
- Hello, cluster config, index and index updates (deltas), requests and
  responses: connected 1.06 s after start, Syncthing's files pulled 0.35 s
  later; 8 files identical both ways (an empty file, a name with an accent
  in NFC, nested folders, a 700 KB multi-block file). Syncthing reported
  100 % completion, a valid remote state, TLS 1.3, client `Fades`, no folder
  errors.
- A modification, an added file and a deletion on each side: 3 s.
- Compression (`Always` on both sides): a 2 MB compressible file cost
  10.2 KB out and 9.9 KB in on Syncthing's counters.
- A 20 MB file with the connection killed mid-way (transfer limited to
  1500 KiB/s so the kill landed): Syncthing to Fades, killed at 9 MB,
  9.78 MB more after the restart, done in 6.5 s; Fades to Syncthing, killed
  at about 9.1 MB, Syncthing kept its temporary file and fetched 8.34 MB
  more, done in 5 s. The restarted Fades node found no false change.
- Keepalive: the connection stayed up through 6 min 11 s of idle time;
  Syncthing pinged every 90 s and nothing disconnected.

**Verified between Fades nodes** (`lib_peer`, library records, 10 s
rounds; times from the edit to the last node's matching snapshot):

- Edits on two nodes at once (titles, ratings, an add, a delete, a new
  playlist, the same track rated on both): 5.4 s, one round.
- A wiped, empty node joining a full one: complete in 13.4 s (its first
  round), with nothing deleted on the full nodes.
- Three devices with one in the middle: a node that only knows the middle
  one received the third node's edits and deletion through it (7.7 s) and a
  re-added (resurrected) track (7 s).
- Kill and restart: a node killed 0.48 s after record files arrived (before
  its import) restarted, kept those files without a conflict copy anywhere,
  and matched (639 tracks) 14.2 s after the restart.
- A receiver taking one named list from a peer: only that list and its
  tracks arrived. Only the library records were checked; the audio files
  are planned by the app and were not part of the run.
- Public relays only (no listening port on either side): both found the
  other's relay address through discovery, connected 2.2 s after start,
  matched in 13.8 s; an edit then took 5.7 s. Three synthetic tracks each.

**Still not verified on a real network**: a direct connection across the
internet (both sites refuse inbound connections), NAT traversal (kept off),
local discovery and mDNS between machines, Syncthing reaching Fades through
a relay, Syncthing 1.x, clock skew (there is no way to shift the clock of
one node short of changing the system clock, which was not done), and the
Mac or Windows as a node. On the Mac used for the tests, outgoing TLS from
freshly built binaries stalled with no server reply and then failed with
"unexpected end of file", while the system's `curl` and `openssl` worked
from the same machine and the same code worked from Linux on the same
network; the Mac's network filter is the likely cause, not established.

## Not verified

- Anything against the real program for the one-shot backup and restore:
  the device shows as pending/unknown until added, a receive-only folder announces
  what it received (the "complete" result relies on that; without it a run
  ends after `settle` with `complete == false`), Syncthing 1.x, the version
  vector rules (any growing value should do), the Request/Response behaviour
  for the program's own block reuse, the `serve` / `generate` command line and
  REST paths used by the interop tests.
- The Luhn variant was checked against the one documented example ID only
  (all four check characters match) and a property test; not against the
  program's own output.
- Memory use on very large folders (the index and block hashes of every file
  are held in memory; 2 million entries is the hard limit).
- Windows and Linux (tests ran on macOS only); file modification times and
  atomic rename over an existing file on Windows.

### Not verified: discovery, relays, NAT, local discovery, engine

Public specification pages read on 2026-12-08 and compared with the code:
local discovery (`/specs/localdisco-v4.html`), global discovery v3
(`/specs/globaldisco-v3.html`) and relay protocol v1 (`/specs/relay-v1.html`).
**Confirmed against those pages**: the local discovery magic `0x2EA7D90B`,
the `Announce` fields (`id` 1, `addresses` 2, `instance_id` 3), UDP port
21027, IPv4 broadcast, IPv6 multicast `ff12::8384`, a 30 to 60 s interval;
global discovery announce (POST of `{"addresses": [...]}`, device ID from the
client certificate, 204 with `Reannounce-After`, 403, 400, 429 with
`Retry-After`), lookup (GET with `device=`, 200 / 400 / 404 / 429), the `/v2/`
path; relay header magic `0x9E79BC40`, message types 0 to 7, response codes
0, 1, 2, 99, 100, the `bep-relay` protocol name, the `SessionInvitation` field
list. Nothing in the code differed from these pages, so nothing was changed in
this review.

**Checked later on 2026-12-08 against Syncthing's source (main) and fixed**:
the default discovery servers were wrong (`discovery-v4/-v6.syncthing.net/v2/?noid`
from memory; the real defaults are `discovery-lookup` with `noannounce` and
`discovery-announce-v4/-v6` with `nolookup`, and `noid` does not exist: a
missing `id` already means the normal chain check); every server was used for
both announce and lookup (now by its flags); only 204 counted as an announce
success (now any 2xx). Confirmed: the relay pool endpoint
`https://relays.syncthing.net/endpoint` and its JSON (`relays[].url`); the
XDR encoding of the relay messages (16-bit and bool fields as 32-bit words);
the `SessionInvitation` field order; relay URLs announced with only `?id`; an
unknown device gets the TLS handshake and greeting and is then closed, and the
program sends it a greeting without its own name (we now do the same). One
real run: a throwaway identity announced to both announce servers (both
answered 2xx) and found its own public IPv4 and IPv6 addresses at the lookup
server 20 s later, so the announce and lookup format works end to end.

Everything below was **not** established and is UNVERIFIED:

- **Announce details**: lookups do not need a client certificate per the
  server code (we send one anyway; harmless); the `Retry-After` on a 404 lookup
  is not honoured (we look up at most once per dial round); 429 is in the spec
  but was not found in the server code.
- **Local discovery details**: the cache lifetime of a heard announcement (the
  page gives none; ours expires after the hint TTL), whether the program
  announces only `tcp://` and `relay://` addresses, and the interplay with a
  real program on the same port (we set address and port reuse).
- **mDNS format**: `_fades-bep._tcp.local.` and its TXT keys are our own
  invention; there is nothing to verify against, and nothing but Fades speaks
  it. The iOS bundle declares `_fades-bep._tcp` in `NSBonjourServices` and has
  `NSLocalNetworkUsageDescription`; on iOS mDNS now goes through the system's
  DNS-SD service instead of `mdns-sd` (raw multicast needs an entitlement the
  app lacks). Measured on the Mac only (2026-12-08, the opt-in test): the
  system service's advertisement was found by `mdns-sd` with its port and
  addresses, and the system service's browse found a running Fades (desktop,
  `mdns-sd`) with its device ID from TXT and its port; an `mdns-sd`
  advertisement made by the test binary itself was not seen by the system
  (most likely a connection blocker on test binaries; not established), so the
  test fails on that Mac. **Not tried on an iPad or iPhone**: the permission
  prompt, the `kDNSServiceErr_PolicyDenied` report when it is off, recovery
  after it is switched on, and behaviour after the app was in the background.
- **NAT traversal**: PCP, NAT-PMP and UPnP were written from the RFCs and the
  UPnP IGD service descriptions and exercised only against our own fake routers
  on loopback. **Never run against a real router.** Gateway detection
  (`/proc/net/route`, `route -n get default`) was tested on parsed samples
  only; Windows has no detection (UPnP discovery by multicast still works).
  Routers that answer with unusual SOAP, several gateways, or a double NAT are
  not handled.
- **Relay wire encoding**: confirmed by reading the source, and on
  2026-12-08 two Fades nodes connected and synced through the public relay
  pool (see "Verified on real network 2026-12-08"). Syncthing through a relay
  was not tried.
- **Relay behaviour**: whether the relay answers `JoinSessionRequest` to both
  sides at once or after both joined; the real ping rate (the program's client
  sends no pings, the server pings every minute; our Ping every 45 s is
  probably harmless); the exact
  `ServerSocket` mapping; relay certificates (we accept any unless an ID is
  given).
- **Interplay with the real program**: the cluster config, index messages
  and deltas, version vectors, `Always` compression, ping and resume were
  exercised against Syncthing 2.2.0 on 2026-12-08 and it accepted them (see
  "Verified on real network 2026-12-08"). Still not checked: an `index_id`
  reset, a true conflict between Syncthing and Fades editing the same file
  (the conflict copy naming), `Metadata` compression, and the one-shot
  backup and restore (`crates/bep/scripts/interop.md`, section 6).
- **Never measured**: behaviour behind real NAT, on Windows, with many peers
  or very large folders; thread counts and memory of a long-running node.
  Linux arm64 and IPv6 addresses through discovery were used on 2026-12-08.
