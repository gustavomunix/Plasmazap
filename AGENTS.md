# WhatsApp Plasma — agent instructions

A native KDE Plasma WhatsApp client written in Rust (cxx-qt) with a Kirigami/QML UI.

## Skills (mandatory)

Skills live in `.agents/skills/`. `.claude/skills` and `.opencode/skills` are symlinks to it.

1. **Start every session by reading `.agents/skills/using-superpowers/SKILL.md`** and follow it. If a skill
   might apply, load it before acting, including before clarifying questions.
2. Workflow skills (Superpowers): brainstorming, writing-plans, executing-plans, subagent-driven-development,
   dispatching-parallel-agents, using-git-worktrees, test-driven-development, systematic-debugging,
   requesting-code-review, receiving-code-review, verification-before-completion, finishing-a-development-branch.
3. **Before any Plasma, Rust, cxx-qt, QML, Kirigami, KF6 or packaging work, consult
   `.agents/skills/kde-plasma-rust/SKILL.md`** and read the reference file it points to. The documented KDE scheme
   wins over ad-hoc choices.

If your harness has no skill tool, read the `SKILL.md` file directly and follow it.

## Where things are

- Design spec: `docs/superpowers/specs/` (authoritative; §8 phases and gate, §14 reference docs).
- Implementation plans: `docs/superpowers/plans/`.
- `../labs/` (recon notes, KDE docs checkout, screenshots) is **outside this repo** and only for research. Never
  import from it or commit it.

## Acceptance gate (every phase, in the dev shell)

1. `cargo build --locked`
2. `cargo clippy --all-targets -- -D warnings`
3. `cargo test`
4. Offscreen smoke test: `QT_QPA_PLATFORM=offscreen timeout 15 ./target/debug/<bin> --smoke` must load Main.qml
   with no QML warnings or errors on stderr, log `SMOKE: window shown <w>x<h>`, and exit 0. Pages added in a phase are also
   smoke-loaded with `--smoke-page=<name>` against `tests/fixtures/app.db`.

Compiling is not enough, and no work counts as done without fresh output from this gate (verification-before-completion).

## Conventions

- Atomic commits: one logical change per commit.
- No hardcoded colours or styling in QML. Use `Kirigami.Theme` and `Kirigami.Units`.
- Every user-visible string goes through `i18n()`/`i18nc()`.
