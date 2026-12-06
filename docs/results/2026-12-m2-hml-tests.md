# M2 exit test: HML's tests on rustron-node

**Verdict: passed.** All 84 runnable HML test files give the same result on rustron-node as on
Node, on Linux (1139 passed, 0 failed) and Windows (1126 passed; the same 5 failures as under Node);
1 file (`vi.mock`) moves to M3.

HML's main-process vitest tests, bundled by `tools/hml-tests/bundle.mjs` and run by
`tools/hml-tests/run.mjs` on `rustron-node`, with `--compare-node` running each bundle on Node too.

## Versions

| | Linux | Windows |
| --- | --- | --- |
| HML | 634a969 (v1.12.3) | 634a969 (v1.12.3), fresh clone + `npm ci --ignore-scripts` |
| Rustron | `m2-main-js` 8e9c920 (rustron-js sources as at efb52b2), local release build | 8e9c920, `rustron-node.exe` from CI run 47578563290 (artifact `rustron-node-windows`) |
| OS | Bazzite (Fedora 45), Linux 7.3.5, x86_64 | Windows 11 Pro 10.0.26300, x86_64 (r3x) |
| Node (`--compare-node`) | v24.22.3 | v24.13.0 |

## Commands

```sh
nice -n 19 cargo build -p rustron-js --release -j 4
node tools/hml-tests/bundle.mjs --hml ~/Documents/GitHub/hml --out /tmp/hml-bundles
node tools/hml-tests/run.mjs --out /tmp/hml-bundles --runtime target/release/rustron-node --compare-node
```

On Windows the same bundles (copied over; they hold no absolute paths) and `run.mjs` ran with
`--hml` pointing at the HML clone and `--runtime rustron-node.exe --compare-node`.

## Test files by status

`bundle.mjs` found 85 test files:

| status | files |
| --- | --- |
| `ok` | 84 |
| `electron` | 0 |
| `vi.mock` | 1 |

Moved to M3 (module mocking needs vitest's module loader):

- `vi.mock`: `tests/main/services.test.ts`
- `electron`: none

## Results

| | Linux | Windows |
| --- | --- | --- |
| rustron-node | 1139 passed, 0 failed | 1126 passed, 5 failed |
| Node | 1139 passed, 0 failed | 1126 passed, 5 failed |
| `run.mjs` exit | 0 | 1 (also 1 under Node) |
| Tests with a different result from Node | none | none |
| Repeat runs | 5 runs + 1 pinned to one CPU (`taskset -c 0`), all identical | 3 runs + 1 pinned to one CPU (`start /affinity 1`), all identical |

No runtime fixes were needed: every test has the same result on rustron-node as on Node, on both
platforms, in every run.

### Windows failures (HML's tests, not Rustron)

The 5 Windows failures fail the same way under Node v24.13.0 on the same machine. They are HML tests
that assume POSIX paths or a Linux environment; HML's own CI runs them on Linux only:

- `tests/main/cli/commands.test.ts` › runCli › uses the profile selected in HML when there are
  several (expects the POSIX path `/m.zip`)
- `tests/main/custom/manualInstall.test.ts` › moveToBackup › reports the backup path when removing
  an original fails (builds a regex from a Windows path without escaping its backslashes)
- `tests/main/custom/service.test.ts` › … › a folder game on Linux launches through its Proton runner
  (POSIX path in the expected argv)
- `tests/main/launch/launcher.test.ts` › launch › launch passes cwd and merged env to spawn, creating
  the compat data dir (reads `env.PATH`; Windows has `Path`)
- `tests/main/launch/shimloader.test.ts` › shimloader launch files › the exe folder is
  `<data folder>/Binaries/Win64` (expects `/` separators)

Windows also counts 8 fewer tests (1131 against 1139): HML skips them on `win32`.

### Per-file table

Passed/failed per test file. Linux columns from the first Linux run; Windows from the first Windows run.

| test | Linux rustron | Linux failed | Linux Node | Node failed | Windows rustron | Windows failed | Windows Node | Node failed |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `tests/main/art/accent.test.ts` | 5 | 0 | 5 | 0 | 5 | 0 | 5 | 0 |
| `tests/main/art/modIcons.test.ts` | 11 | 0 | 11 | 0 | 11 | 0 | 11 | 0 |
| `tests/main/art/protocol.test.ts` | 7 | 0 | 7 | 0 | 7 | 0 | 7 | 0 |
| `tests/main/art/steamArt.test.ts` | 17 | 0 | 17 | 0 | 17 | 0 | 17 | 0 |
| `tests/main/catalog/catalog.test.ts` | 12 | 0 | 12 | 0 | 12 | 0 | 12 | 0 |
| `tests/main/catalog/ecosystem.test.ts` | 9 | 0 | 9 | 0 | 9 | 0 | 9 | 0 |
| `tests/main/cli/commands.test.ts` | 26 | 0 | 26 | 0 | 25 | 1 | 25 | 1 |
| `tests/main/cli/shim.test.ts` | 2 | 0 | 2 | 0 | 1 | 0 | 1 | 0 |
| `tests/main/cli/transport.test.ts` | 3 | 0 | 3 | 0 | 0 | 0 | 0 | 0 |
| `tests/main/config/configFiles.test.ts` | 5 | 0 | 5 | 0 | 4 | 0 | 4 | 0 |
| `tests/main/custom/cover.test.ts` | 7 | 0 | 7 | 0 | 7 | 0 | 7 | 0 |
| `tests/main/custom/customGames.test.ts` | 9 | 0 | 9 | 0 | 9 | 0 | 9 | 0 |
| `tests/main/custom/detect.test.ts` | 7 | 0 | 7 | 0 | 7 | 0 | 7 | 0 |
| `tests/main/custom/loaders.test.ts` | 6 | 0 | 6 | 0 | 6 | 0 | 6 | 0 |
| `tests/main/custom/manualInstall.test.ts` | 9 | 0 | 9 | 0 | 8 | 1 | 8 | 1 |
| `tests/main/custom/service.test.ts` | 46 | 0 | 46 | 0 | 45 | 1 | 45 | 1 |
| `tests/main/deploy/deploy.test.ts` | 34 | 0 | 34 | 0 | 34 | 0 | 34 | 0 |
| `tests/main/ghcatalog/client.test.ts` | 14 | 0 | 14 | 0 | 14 | 0 | 14 | 0 |
| `tests/main/ghcatalog/install.test.ts` | 27 | 0 | 27 | 0 | 27 | 0 | 27 | 0 |
| `tests/main/ghcatalog/service.test.ts` | 10 | 0 | 10 | 0 | 10 | 0 | 10 | 0 |
| `tests/main/github/api.test.ts` | 40 | 0 | 40 | 0 | 40 | 0 | 40 | 0 |
| `tests/main/github/assets.test.ts` | 14 | 0 | 14 | 0 | 14 | 0 | 14 | 0 |
| `tests/main/github/token.test.ts` | 4 | 0 | 4 | 0 | 4 | 0 | 4 | 0 |
| `tests/main/github/url.test.ts` | 5 | 0 | 5 | 0 | 5 | 0 | 5 | 0 |
| `tests/main/install/archive.test.ts` | 10 | 0 | 10 | 0 | 8 | 0 | 8 | 0 |
| `tests/main/install/folder.test.ts` | 2 | 0 | 2 | 0 | 2 | 0 | 2 | 0 |
| `tests/main/install/installer.test.ts` | 42 | 0 | 42 | 0 | 42 | 0 | 42 | 0 |
| `tests/main/install/planInstall.test.ts` | 43 | 0 | 43 | 0 | 43 | 0 | 43 | 0 |
| `tests/main/launch/launchPlan.test.ts` | 19 | 0 | 19 | 0 | 19 | 0 | 19 | 0 |
| `tests/main/launch/launcher.test.ts` | 26 | 0 | 26 | 0 | 25 | 1 | 25 | 1 |
| `tests/main/launch/melonloader.test.ts` | 8 | 0 | 8 | 0 | 8 | 0 | 8 | 0 |
| `tests/main/launch/processes.test.ts` | 30 | 0 | 30 | 0 | 30 | 0 | 30 | 0 |
| `tests/main/launch/proxyLoaders.test.ts` | 8 | 0 | 8 | 0 | 8 | 0 | 8 | 0 |
| `tests/main/launch/runners.test.ts` | 3 | 0 | 3 | 0 | 3 | 0 | 3 | 0 |
| `tests/main/launch/shimloader.test.ts` | 8 | 0 | 8 | 0 | 7 | 1 | 7 | 1 |
| `tests/main/logs/logTail.test.ts` | 4 | 0 | 4 | 0 | 4 | 0 | 4 | 0 |
| `tests/main/nexus/api.test.ts` | 21 | 0 | 21 | 0 | 21 | 0 | 21 | 0 |
| `tests/main/nexus/games.test.ts` | 18 | 0 | 18 | 0 | 18 | 0 | 18 | 0 |
| `tests/main/nexus/nxm.test.ts` | 16 | 0 | 16 | 0 | 16 | 0 | 16 | 0 |
| `tests/main/nexus/oauth.test.ts` | 8 | 0 | 8 | 0 | 8 | 0 | 8 | 0 |
| `tests/main/nexus/pages.test.ts` | 10 | 0 | 10 | 0 | 10 | 0 | 10 | 0 |
| `tests/main/profiles/copyMods.test.ts` | 5 | 0 | 5 | 0 | 5 | 0 | 5 | 0 |
| `tests/main/profiles/profiles.test.ts` | 22 | 0 | 22 | 0 | 22 | 0 | 22 | 0 |
| `tests/main/secrets.test.ts` | 3 | 0 | 3 | 0 | 3 | 0 | 3 | 0 |
| `tests/main/security.test.ts` | 25 | 0 | 25 | 0 | 25 | 0 | 25 | 0 |
| `tests/main/share/modDetails.test.ts` | 4 | 0 | 4 | 0 | 4 | 0 | 4 | 0 |
| `tests/main/share/syncImport.test.ts` | 11 | 0 | 11 | 0 | 11 | 0 | 11 | 0 |
| `tests/main/snapshotPath.test.ts` | 2 | 0 | 2 | 0 | 2 | 0 | 2 | 0 |
| `tests/main/steam/installedApps.test.ts` | 5 | 0 | 5 | 0 | 5 | 0 | 5 | 0 |
| `tests/main/steam/protonPrefix.test.ts` | 13 | 0 | 13 | 0 | 13 | 0 | 13 | 0 |
| `tests/main/steam/steam.test.ts` | 21 | 0 | 21 | 0 | 21 | 0 | 21 | 0 |
| `tests/main/steam/vdf.test.ts` | 13 | 0 | 13 | 0 | 13 | 0 | 13 | 0 |
| `tests/main/store/settings.test.ts` | 12 | 0 | 12 | 0 | 12 | 0 | 12 | 0 |
| `tests/main/sync/apply.test.ts` | 19 | 0 | 19 | 0 | 19 | 0 | 19 | 0 |
| `tests/main/sync/bases.test.ts` | 4 | 0 | 4 | 0 | 4 | 0 | 4 | 0 |
| `tests/main/sync/client.test.ts` | 20 | 0 | 20 | 0 | 20 | 0 | 20 | 0 |
| `tests/main/sync/configMerge.test.ts` | 25 | 0 | 25 | 0 | 25 | 0 | 25 | 0 |
| `tests/main/sync/follower.test.ts` | 47 | 0 | 47 | 0 | 47 | 0 | 47 | 0 |
| `tests/main/sync/lock.test.ts` | 4 | 0 | 4 | 0 | 4 | 0 | 4 | 0 |
| `tests/main/sync/owner.test.ts` | 24 | 0 | 24 | 0 | 24 | 0 | 24 | 0 |
| `tests/main/sync/revision.test.ts` | 6 | 0 | 6 | 0 | 6 | 0 | 6 | 0 |
| `tests/main/thunderstore/docs.test.ts` | 6 | 0 | 6 | 0 | 6 | 0 | 6 | 0 |
| `tests/main/thunderstore/download.test.ts` | 6 | 0 | 6 | 0 | 6 | 0 | 6 | 0 |
| `tests/main/thunderstore/modDeps.test.ts` | 1 | 0 | 1 | 0 | 1 | 0 | 1 | 0 |
| `tests/main/thunderstore/packageIndex.test.ts` | 19 | 0 | 19 | 0 | 19 | 0 | 19 | 0 |
| `tests/main/thunderstore/recent.test.ts` | 7 | 0 | 7 | 0 | 7 | 0 | 7 | 0 |
| `tests/main/thunderstore/resolve.test.ts` | 31 | 0 | 31 | 0 | 31 | 0 | 31 | 0 |
| `tests/main/thunderstore/search.test.ts` | 14 | 0 | 14 | 0 | 14 | 0 | 14 | 0 |
| `tests/main/updater.test.ts` | 17 | 0 | 17 | 0 | 17 | 0 | 17 | 0 |
| `tests/main/updates/backgroundChecks.test.ts` | 4 | 0 | 4 | 0 | 4 | 0 | 4 | 0 |
| `tests/main/windowFrame.test.ts` | 9 | 0 | 9 | 0 | 9 | 0 | 9 | 0 |
| `tests/share/client.test.ts` | 24 | 0 | 24 | 0 | 24 | 0 | 24 | 0 |
| `tests/share/hmlFile.test.ts` | 17 | 0 | 17 | 0 | 16 | 0 | 16 | 0 |
| `tests/share/r2modman.test.ts` | 10 | 0 | 10 | 0 | 10 | 0 | 10 | 0 |
| `tests/share/safeFileName.test.ts` | 3 | 0 | 3 | 0 | 3 | 0 | 3 | 0 |
| `tests/shared/bepinexCfg.test.ts` | 4 | 0 | 4 | 0 | 4 | 0 | 4 | 0 |
| `tests/shared/ghTag.test.ts` | 24 | 0 | 24 | 0 | 24 | 0 | 24 | 0 |
| `tests/shared/hmlManifest.test.ts` | 25 | 0 | 25 | 0 | 25 | 0 | 25 | 0 |
| `tests/shared/ipc.test.ts` | 9 | 0 | 9 | 0 | 9 | 0 | 9 | 0 |
| `tests/shared/messages.test.ts` | 1 | 0 | 1 | 0 | 1 | 0 | 1 | 0 |
| `tests/shared/modDeps.test.ts` | 8 | 0 | 8 | 0 | 8 | 0 | 8 | 0 |
| `tests/shared/modIdentity.test.ts` | 4 | 0 | 4 | 0 | 4 | 0 | 4 | 0 |
| `tests/shared/modLog.test.ts` | 5 | 0 | 5 | 0 | 5 | 0 | 5 | 0 |
| `tests/shared/protonOptions.test.ts` | 1 | 0 | 1 | 0 | 1 | 0 | 1 | 0 |
