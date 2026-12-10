# Interop tests against the official program

These tests start two loopback instances of the official Syncthing and run
`fades-bep` against them. They are **never part of `scripts/check.sh`**: every
test is `#[ignore]`d and does nothing unless you ask for it. They were written
from the public documentation and **have not been run yet** (at the time of
writing no official binary was ever started by this project). Expect to fix
small things (command line flags, REST paths, config element names) on the
first run; a failing case is information, not necessarily a bug in the crate.

## 1. Get the binary (once, by hand)

Do this in a NEW, empty folder outside the repository, for example
`~/syncthing-interop/`. Never put the binary in the repository.

1. Open the project's release page (`https://github.com/syncthing/syncthing/releases`)
   and pick one release. Take the archive for your system
   (`syncthing-macos-arm64-vX.Y.Z.zip`, `syncthing-linux-amd64-vX.Y.Z.tar.gz`,
   `syncthing-windows-amd64-vX.Y.Z.zip`, ...). Test 2.x first; the same tests
   can be run against a 1.x release.
2. From the same release take the checksum list (`sha256sum.txt.asc`).
3. Compare the SHA-256 of your download with the line for that file:
   `shasum -a 256 syncthing-macos-arm64-vX.Y.Z.zip` (Linux: `sha256sum`).
   **Do not run anything if they differ.**
4. Better: also verify the signature of `sha256sum.txt.asc` with the project's
   release key (documented at `https://syncthing.net/security/`):
   `gpg --verify sha256sum.txt.asc`.
5. Unpack the archive, keep the `syncthing` file, and note the version it
   prints with `./syncthing --version`.

## 2. Run the tests

```sh
FADES_BEP_SYNCTHING=$HOME/syncthing-interop/syncthing-vX.Y.Z/syncthing \
  nice -n 19 cargo test -p fades-bep --test interop -j 3 -- --ignored --test-threads=1 --nocapture
```

`--test-threads=1` matters: each test starts its own instance and they must
not overlap.

What each test does (all in temporary folders, all on `127.0.0.1`):

| Test | Checks |
|---|---|
| `backup_then_byte_compare` | A backup of a small tree (empty file, multi-block file, nested directories, an empty directory, a name with an accent) arrives byte-identical in the receive-only folder, and the run ends "complete" (the instance's own index confirmed every file). |
| `restore_byte_compare` | A restore from that folder into an empty directory is byte-identical. |
| `a_changed_file_sends_only_the_changed_blocks` | After changing one block of a 5-block file, the second backup moves at most two blocks. |
| `a_wrong_device_id_is_refused` | A wrong device ID gives `WrongDevice` and nothing arrives. |

## 3. What the harness does to stay safe

- Creates the config with `syncthing generate`, then switches off, **before the
  first start**: global discovery, local discovery, relays, NAT traversal and
  usage reporting (`urAccepted = -1`), and sets the listen address to
  `tcp://127.0.0.1:<free port>`. If one of those elements is not in the
  generated `config.xml` the test stops with a message instead of starting.
- Sets `HOME` and `STNODEFAULTFOLDER=1` for the child so nothing is created
  outside the temporary folder (no default `~/Sync` folder).
- The REST port is `127.0.0.1:<free port>` (never 8384 and never 8766).
- Only the instance's own process handle is killed, when the test ends.
- The folder on the instance is receive-only with trash-can versioning.

## 4. Clean up

The temporary folders are removed when the tests end. Delete the binary folder
yourself when you are done. After a crashed run, check for a leftover
`syncthing` process that you started (`ps`), and stop only that one.

## 5. What to report

The version, the platform and, for each test, pass or fail with the printed
status lines. In particular note: does the instance's receive-only folder
announce the files it received (the "complete" result depends on it), is the
device shown as unknown until it is added, and does it accept our certificate
without changes.

## 6. What these four tests do not cover (still never run against the program)

The four tests above exercise the one-shot backup and restore path
(`run_backup`, `run_restore`). The sync engine (`engine::SyncEngine` behind a
`Node`) has no interop test yet; it is tested in-process against itself
(`src/tests/engine_tests.rs`). On 2026-12-08 it was run by hand against
Syncthing 2.2.0 with `examples/sync_peer.rs` (two-way sync, a delete,
compression, resume of a 20 MB file, keepalive, discovery, one-sided accept;
results in `docs/fades-bep.md`, "Verified on real network 2026-12-08").
Still open from the list below: a concurrent edit (conflict files), the
delta check after a restart (not watched in the instance's log), local
discovery, and the instance reaching us through a relay. The list, as
first written:

1. Two-way sync with a send-receive folder on the instance: a file created on
   each side arrives on the other; a delete travels; a concurrent edit makes a
   conflict file on the instance's side and goes to our resolver on ours.
2. Delta indexes: stop and restart our node; the instance must not resend its
   whole index (watch its log for the index sequence it announces).
3. The ClusterConfig compression setting: with `compress_data` on, the
   instance accepts compressed `Response` messages and sends compressed ones.
4. Local discovery on UDP 21027 (enable it on the instance, not in these
   tests, which switch it off) and the relay pool (needs the internet).

None of the network features (UPnP, NAT-PMP, PCP, the relay pool, global and
local discovery, mDNS) can be checked with this harness, which turns them off
on purpose; see "Never run against a real counterpart" in
`docs/fades-bep.md`.
