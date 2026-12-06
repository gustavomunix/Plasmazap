# Agent skills

Canonical location. `.claude/skills` and `.opencode/skills` are relative symlinks to this directory. Codex and other
harnesses that read `.agents/skills` find it directly.

## Superpowers (vendored)

Upstream: Superpowers by Jesse Vincent (https://github.com/obra/superpowers), version **7.0.2** (`package.json`),
copied from a local checkout on 2026-12-06. MIT license: `SUPERPOWERS-LICENSE`. The skills are unmodified.

Vendored: using-superpowers, brainstorming, writing-plans, executing-plans, subagent-driven-development,
dispatching-parallel-agents, using-git-worktrees, test-driven-development, systematic-debugging,
requesting-code-review, receiving-code-review, verification-before-completion, finishing-a-development-branch.

Upstream injects `using-superpowers` with a SessionStart hook. Here, `AGENTS.md` (and `CLAUDE.md`, a symlink to it)
tells every agent to load it first.

To update: replace each directory with the same-named one from `skills/` in the new upstream release
(`rm -r <name> && cp -r <upstream>/skills/<name> .`), refresh `SUPERPOWERS-LICENSE`, and bump the version above.

## kde-plasma-rust (project reference)

Local skill. It indexes KDE developer docs (develop-kde-org, CC-BY-SA-4.0) copied into `kde-plasma-rust/references/`.
See `kde-plasma-rust/SKILL.md` for attribution and how to refresh it.
