# P1 final review (L1g integration)

Integration evidence for the P1 chats phase (lots L1a–L1g merged, branch
`lot/p1-l1g`). Merge into `main` is left for the integrator — see the
blocking question below.

## Exit gate (Task 16 Step 3)

| Gate | Result |
|---|---|
| `cargo build --locked` | green (2m24s) |
| `cargo clippy --all-targets -- -D warnings` | green |
| `cargo test --locked` | green, 127 passed / 0 failed |
| `tests/smoke.sh` (P0 pages) | green, zero QML warnings |
| `tests/smoke-p1.sh` (fixture + 18 P1 pages + main) | green, replay `2/40/6/1/1/3` twice, zero QML warnings |
| `scripts/kill9-gate.sh` (hook contract + boot/kill/reboot + crash window + redelivery) | green, 8 PASS lines |
| `nix build .#default` + `scripts/nix-smoke.sh` (main checkout) | **not run** — no nix daemon socket in this sandbox (`cannot create Unix domain socket: Operation not permitted`); already inside the dev shell (rustc 1.100.0), so build/smoke above use the same toolchain |
| `cpack -G TGZ` (CMake build dir, P0 Task 18 rule) | **not run** — no CMake build dir exists in the tree and packaging files are untouched by every P1 lot |

## Findings

- `tests/smoke-p1.sh` loads pushable pages only. The five QML components
  (`ChatDelegate`, `ChatContextMenu`, `Composer`, `MessageDelegate`,
  `ReferencedMessage`) fail standalone loads by design (Menu root /
  required delegate properties / Kirigami layout context); their owning
  pages (`ChatListPage`, `ChatPage`) compile and instantiate them, so page
  loads cover them. Recorded in the script header.
- `scripts/kill9-gate.sh` replicates the `IntakeHooks::persist_batch`
  transaction shape (`BEGIN IMMEDIATE` + upserts + `COMMIT`) through the
  `sqlcipher` CLI — no shell reaches the crate intake path directly. The
  hook ordering that makes the shape sufficient (Err withholds the
  receipt) is pinned by `backend::messages::history` tests run in-gate,
  and CLI-seeded databases were proven readable through the app's own
  `open_p1` (temporary probe, removed before commit).
- Task 17 Step 1 needs no action: all seven P1 lots plus the P1 review
  fixes are already merged in this tree (`386d23e` L1a … `978621d` L1e).
- Task 17 Step 4 (merge into `main`) not done — integrator decision.

## P2 backlog

1. Media/voice/poll timeline delegates and send paths (text only in alpha).
2. Calls: real signalling behind the notification Accept/Decline UI.
3. Content for the placeholder pages (updates, communities, media grid,
   group info management) and message edits beyond display.
4. Automate the README live text-chat extension into `scripts/live-smoke.sh`
   (human + secondary phone; never in automated tests).
5. Run `nix build .#default` + `scripts/nix-smoke.sh` + `cpack -G TGZ` on
   the merged tree on a machine with a nix daemon.
