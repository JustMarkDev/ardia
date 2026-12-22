# Naming crash and freeze frames

Mac crashes (`$exception` from `native_crash` / `helper_crash`) and `app_freeze` events send their native frames as
offsets: `Chromium Framework + 0x318e860`, `Ardia + 0x327180`. Each event also lists the UUID of every image it names
(`crash_images`, `freeze_images`). The dashboard shows a function name instead of the offset wherever that build's
symbols are published. Linux crashes (#13229) send the same fields, with a 40-digit GNU build ID as the UUID; see
[Linux](#linux).

## Where a freeze's frames come from

`ardia-profile` samples `app_freeze` stacks on the Mac. `freeze/watch.rs` schedules samples, `freeze/macos.rs` reads
the main thread and dyld images, and `freeze/walk.rs` follows the frame pointers. `freeze/mod.rs` resolves
the saved addresses and builds the event signature.

- A watchdog thread wakes when the main run loop goes busy (`runloop.rs` → `freeze::busy_began`) and sleeps until the
  busy stretch reaches 300 ms, 100 ms before the event floor, because the system may fire its timer late. It then suspends the main thread up to 3 times, 100 ms apart, reads its
  registers and walks the frame-pointer chain (32 frames at most). It never allocates or locks while the thread is
  suspended, and it takes no sample with a debugger attached.
- The stretch's first sample taken after the stretch began is the one the event keeps, on the `Hang` (`stack`),
  with `samples` (how many of the 3 landed) and `app_active` (`NSApp.isActive` at the 300 ms mark, from
  `DidBecomeActive`/`DidResignActive`). Those notifications are delivered by the main thread, so a switch made while
  it is frozen is only seen once it runs again: `app_active` is the state the freeze began in (the last change the
  main thread handled), not a live read. A freeze the watchdog could not sample (a debugger was attached, every
  attempt failed, or it only began watching after the freeze did) says `samples: 0` and has no frames, rather than
  borrowing another freeze's stack.
- Addresses are turned into `image + offset` when the `Hang` is built, from the image ranges the sampler read from dyld
  (the `Ardia` executable, `Chromium Framework`, and the dyld shared cache's start address and length). Only `Ardia`
  and `Chromium Framework` get a UUID in `freeze_images`; a frame in the shared cache is `system + offset` and the
  cache's UUID goes in `freeze_system_cache`, because the cache's symbols are not ours to publish.
- `freeze_frames` is one short word per frame, innermost first: `s547c20 C2d442c A327180` is `system + 0x547c20`, then
  `Chromium Framework + 0x2d442c`, then `Ardia + 0x327180`. Builds up to 0.2.53-nightly.3 sent the outermost first, as
  objects in the crash reports' shape; every reader takes both. `freeze_late_frames` is the newest sample of a longer
  freeze, sent when it differs from the first.
- `wait` says what the main thread was doing at the newest sample and `cause` says which kind of work held it. Both are
  closed lists in `freeze/cause.rs`, worked out on the reporter thread from the names of the macOS functions between the
  leaf and our own first frame (`dladdr`). The names stay on the Mac. Linux reads `wait` from
  `/proc/self/task/<tid>/syscall` and Windows from the system call stub the main thread is stopped in; neither takes a
  stack, so `cause` is empty there.
- `main_cpu_pct`, `machine_cpu_pct` and `page_ins` cover the time from the first sample to the freeze's end
  (`freeze/load.rs`), and are empty when that is under 50 ms. They split a `cpu` leaf whose thread barely ran into
  `page_in` (reading memory back from disk) and `starved` (every processor busy elsewhere).
- A freeze that is force quit before its 10-second live report is sent by the next launch from `freeze-note`
  (`stuck_note.rs`), with `freeze_ongoing: true`. Its frames, image UUIDs and `$app_version` are those of the build that
  froze, not of the one that sends it, so readers need no special case. The note is taken once, at the first look 2
  seconds in, so its `freeze_ms` is about 2,000 and means "at least"; a live report's is 10,000. The event's time and
  `$session_id` are the sending launch's.
- `signature` is `sig_<hash>` of the thread and the top 3 frames in our own images (UUID and offset, so a rebuild
  makes a new signature). With no own frame, or no sample, it stays `none_main`.

## Crash reports that are lost on purpose

The next launch reads the crash reports (`crates/ardia-telemetry/src/native_crash/`). Three rare ones are never sent,
because the other choice is sending a crash twice or sending one that belongs to another copy:

- **Ardia crashes again while it reports.** Scan progress and the queued crash are saved one after the other by the same
  worker. Another save already waiting can write the progress first, so a crash within that moment loses the report.
- **Windows, the first launch with an engine that keeps dumps apart.** Dumps count from a moment noted
  as telemetry starts, so a crash before then, or before the note reaches the disk, is never read.
- **macOS, a helper that started after the last mark of a run that then died.** Nothing proves the process ID was still
  ours, so it isn't claimed.

## How it works

1. **Symbols ship with each build.** Engine CI (via `scripts/publish-engine.sh`) uploads `ArdiaCore-<key:12>-symbols.tar.xz` and
   `-uuids.txt` to each `engine-<key:12>` release. Since #2396, `scripts/release.sh` does the same for the app
   (`Ardia-<version>-symbols.tar.xz` and `-uuids.txt` on `v<version>`). See `.agents/guides/releasing-reference.md` › Engines.
2. **A job names the frames.** `scripts/symbolicate-frames.mjs` runs every hour (`.github/workflows/symbolicate.yml`):
   - it reads the distinct crash and freeze stacks of the last 14 days (the `reader` ClickHouse user);
   - for each image UUID it hasn't named, it finds the release whose `-uuids.txt` lists it, downloads that release's
     symbols archive and unpacks only that image's DWARF file;
   - it reads the file's Mach-O symbol table and demangles the names (`swift-demangle`, `c++filt`). There is no
     `atos`, so it runs on Linux;
   - a stack holds the crashing instruction first and return addresses after it. A return address is looked up one byte
     earlier, because after a call that never returns it is already the start of the next function;
   - it writes one row per frame to `sandbox.ardia_frame_symbols`: UUID, offset, image, function, offset inside the
     function, and source.
   Maps are cached per UUID (`dist/frame-symbols/maps`, gzipped, with the Actions cache keyed by their content), so a
   UUID is downloaded once and later offsets only cost a lookup. A frame named from a dSYM is named once. One with no
   symbols (`none`), outside every named function (`outside`) or named from a match map (`match`) is tried again after a
   day, so a dSYM published later replaces it.
3. **The dashboard reads the names.** Errors and Performance › Freezes look up the frames they show in
   `ardia_frame_symbols` (`apps/dashboard/src/server/frame-symbols.ts`). A named frame reads
   `MenuTarget.undoOrReopenClosedTab(_:) + 400`. An unnamed one keeps its raw offset. Hover a freeze place to see both.
   If the table is missing or ClickHouse is down, everything stays raw.

The engine's dSYMs carry function names only (`symbol_level=0`, no line tables), so names have no file and line.
For file and line in the app's own code, use `scripts/symbolicate-crash.sh` (atos) on a Mac.

## Linux

The same job, store, maps and table name Linux crash frames. Only the reading differs (`scripts/symbols/elf.mjs`):

- **Images.** The app library arrives as `libardia app.so` (crash reports write `_` as a space) and the browser binary
  as `ardia`. The archives call them `libardia_app_host.so` and `chrome`. Only the build ID links the two, so never
  match by name. An offset counts from the image's lowest `PT_LOAD` address, which is Crashpad's module base.
- **Where the symbols are.** The app library: `Ardia-<version>-linux-<cpu>-symbols.tar.xz` on `v<version>`, since
  0.2.53-nightly.3. The browser binary, crash handler and GPU libraries: `ArdiaCore-<key:12>-linux-<cpu>-symbols.tar.xz`
  on `engine-<key:12>`. Each holds `.build-id/<2>/<38>.debug` files.
- **Finding a build ID.** Linux publishes no `-uuids.txt`. The job opens the archives of the newest release first, then
  the last 2 engines in that release's own `prebuilt-engines-linux*.tsv`, at most 24 archives a run. It keeps the IDs
  an archive holds in `maps/<tag>--<archive>.ids`, so an archive without the wanted ID isn't downloaded again.
- **Untrusted archives.** Only entries with that exact path are read, through a pipe and never onto disk, up to 512 MB
  each. The ELF file's own build ID must be the wanted one.
- **Return addresses** are looked up as on the Mac, one byte earlier.
- **What stays raw.** System libraries, whose build IDs aren't sent, and app libraries from before 0.2.53-nightly.3.
- **One name per address.** A stored name belongs to a build ID and an offset, not to the frame's place in the stack. If
  one build's crashes have the same offset both as the innermost frame and as a return address, and it is exactly where a
  function starts, both show the same name. That is rare enough to accept (#13766).
- **The dashboard shows these names** once the job has stored them. Its `IMAGE_ID` pattern
  (`apps/dashboard/src/lib/native-frames.ts`) takes UUIDs and 40-digit build IDs.

`scripts/linux/symbolize.py` names one report by hand when you already have the archive.

## Ranking causes

`node scripts/telemetry-causes.mjs` ranks what froze, crashed or stopped a page by the people it reached, for the newest
nightly against the one before it (`--build`, `--against`), as people per 1,000 on that build. It says what share of the
events has a cause someone can act on. An exception is named by the system calls nearest our code, not by the exception
machinery above them. An offset means something else in every build, so it is never compared; `--names` turns offsets
into function names from the published symbols (slow the first time, then cached in `dist/frame-symbols`).

`scripts/queries/` holds saved queries; run one with `node scripts/telemetry-sql.mjs < scripts/queries/<name>.sql`.
`linux-long-freezes.sql` lists Linux freezes of 5 seconds or more over 7 days, one row per `wait`. Its columns are: wait,
people, ended, still frozen at 10 s, median seconds, longest seconds, median minutes since the same session's last one,
main thread and machine processor share, commonest activities, commonest last actions, builds. A freeze over 10 seconds
can count in both `ended` and `still frozen`. A session sends at most 5 freezes, so a repeating one is undercounted.
Builds up to 0.2.53-nightly.4 send no `wait`.

## Which version crashed

A Mac crash report can name a newer version than the one that crashed, when an update overwrote the app while it ran
(#13967). The `Ardia` build ID in `crash_images` is always the one that ran, so every count by version goes by it and
keeps the label only for a build it can't match:

- `scripts/symbols/build-versions.mjs` reads the published `Ardia-<version>-uuids.txt` files (straight from the release,
  no API quota, cached in `dist/frame-symbols/uuids`). `crashedVersionSql(label, builds)` puts them into a query.
  `scripts/telemetry-causes.mjs` uses both and lists the crashes whose report named another version.
- The dashboard reads the same files (`apps/dashboard/src/server/build-versions.ts`) for the versions in the
  repository's release tags, newest first and a limited number per load, and keeps them in memory. Errors says so on a
  crash whose report named another version, and the pages say when GitHub hasn't given every list.
- Both use one rule, `apps/dashboard/src/lib/published-builds.ts`: an ID published with two versions names neither.

Never take the versions or the build IDs from events: anyone can send one with the app's public key, and a single forged
`app_freeze` could move every crash of a build. Never use the `Chromium Framework` build ID for this: several versions share one engine.

## Out-of-memory crashes

Every process that runs out of memory stops at the same address, `partition_alloc::internal::OnNoMemoryInternal`, so the
address and the signal say nothing about the cause. `apps/dashboard/src/lib/memory-stop.ts` finds the first function
below that stop which isn't the allocator or V8's own way of giving up, and that function is the group. Dashboard ›
Errors and `scripts/telemetry-causes.mjs --names` both use it. It needs function names: a crash whose stop has no name
stays in its signal's group. When a new helper shows up as a cause, add it to `PASSES_IT_ON`.

## Builds without a dSYM

0.2.47 and 0.2.48 were built and published on a Mac before #2396 landed, and the build artifacts that held their
archives have expired. No dSYM exists for their `Ardia` binary (`6c57f7df…`, `723e5f9d…`).
`scripts/symbols/name-stripped-build.mjs` names such a build from the shipped binary, best evidence first:

- **`objc`**: the binary's own Objective-C class tables (`dyld_info -objc`), which give exact names;
- **`code`**: a function whose code is byte-identical (PC-relative fields masked) to exactly one function in a nearby
  build that has a dSYM, for example a CI release candidate's `build` artifact (kept 3 days);
- **`(by position)`**: changed code, named by its slot between two identical neighbours.

On 0.2.47, code matches agreed with the Objective-C names on 3,426 of the 3,427 methods both covered, ignoring category
labels (`+[ArdiaEarlyWindow pageMoved:]` vs `+[ArdiaEarlyWindow(Pages) pageMoved:]`). The one miss is a method two
classes implement with byte-identical code, and there the Objective-C name wins. The tool writes a symbol map (source
`match`); upload it to that version's release as `Ardia-<version>-symbol-map.tsv.gz` and the job picks it up:

```sh
node scripts/symbols/name-stripped-build.mjs --target <shipped Ardia.app>/Contents/MacOS/Ardia \
  --sibling <nearby Ardia.xcarchive>/Products/Applications/Ardia.app/Contents/MacOS/Ardia \
  --dsym <nearby Ardia.xcarchive>/dSYMs/Ardia.app.dSYM/Contents/Resources/DWARF/Ardia \
  --out Ardia-<version>-symbol-map.tsv.gz
gh release upload v<version> -R ardia-browser/ardia Ardia-<version>-symbol-map.tsv.gz
```

Hermes frames stay raw: no Hermes dSYM is published. Older engines (0.2.44 to 0.2.46 and early 0.2.47 nightlies)
were published without symbols, so their frames stay raw too. `.agents/guides/releasing-reference.md` › Engines explains how to backfill one.

## Running it

```sh
set -a; . ~/.config/ardia/telemetry.env; set +a
node scripts/symbolicate-frames.mjs --dry-run              # print what it would store, write nothing
node scripts/symbolicate-frames.mjs --maps <dir of maps>   # with TRIAGE_CLICKHOUSE_PASSWORD set: write the names
node scripts/symbolicate-frames.mjs --help
```

The workflow needs three repository secrets: `TELEMETRY_CLICKHOUSE_URL` (the public ClickHouse HTTPS endpoint, as in
`~/.config/ardia/telemetry.env`), `TELEMETRY_CLICKHOUSE_READER_PASSWORD` (the `reader` user) and
`TELEMETRY_CLICKHOUSE_SANDBOX_PASSWORD` (the `sandbox` user, which can only write `sandbox.*`). Until all three are
set, it names nothing: the run stays green, with a warning and a summary that list the missing secrets.

The `sandbox` user doesn't have its own password yet. `infra/telemetry/hexclave.deploy.ts` sets
`CLICKHOUSE_SANDBOX_PASSWORD`, and `infra/dashboard/hexclave.deploy.ts` sets `TRIAGE_CLICKHOUSE_PASSWORD`, both from
`TELEMETRY_CLICKHOUSE_ADMIN_PASSWORD`. So putting that value into GitHub would hand Actions the admin password. Before
enabling the workflow:
1. Create a new Hexclave secret, for example `TELEMETRY_CLICKHOUSE_SANDBOX_PASSWORD`.
2. Point both of those deploy entries at it (`SECRETS` in `infra/shared.ts`) and deploy telemetry and the dashboard.
3. Store that same value as the repository secret. The job creates the table itself. Each run's summary lists how many frames it
named by source and image, and which builds had no symbols.

Tests: `node --test scripts/symbols/symbols.test.mjs`. It covers Mach-O and ELF parsing and offset math on generated
binaries, an end-to-end run against a generated release served by a fake GitHub, and, on macOS, a real clang +
dsymutil dSYM checked against atos.
