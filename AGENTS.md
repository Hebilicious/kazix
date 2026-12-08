# Agent instructions for this repository

## Source of truth
- **Single source of truth over ADRs:** Code, specs (`pkl/`, `crates/*/README.md`), `AGENTS.md`, and `README.md` own what Kazix does. Never duplicate them in an ADR.
- **Anti-ADR-slop rules (`context/decisions/NNNN-title.md`):**
  - **Never create an ADR unasked.** You may proactively offer an ADR in chat when a decision is hard to reverse, surprising without context, and resolves a real trade-off, but write nothing until the owner explicitly says yes (or asks for an ADR directly).
  - **Owner-reviewed only on `main`.** Every living ADR on `main` must be explicitly reviewed and approved by the owner. Unreviewed AI-written ADRs, session diaries, commit logs, benchmark scoreboards, WIP branch status notes, and incident post-mortems never go on `main`.
  - **WHY-only content.** Record only why the owner made the decision and which real alternatives were rejected. Numbers are strictly monotonic (`0001`, `0002`, …) and never reused.
  - **Retire off `main`.** Preserve historical or superseded ADRs on `archive/adr-history` (pushed to `origin/archive/adr-history`) and delete them from `main`; never keep unreviewed ADR archives under `context/archive/` where agents and `rg` read them.
  - **Read scope:** Read ADRs only when changing or diagnosing the area they govern; to use Kazix, read its skill, `--help`, or `README.md`.

## Architecture & reference
- **Workspace:** Rust Cargo workspace (`crates/kazix-core`, `crates/kazix-cli`, `crates/kazix-app`), Pkl config schema (`pkl/`), and Composite GitHub Action (`action/`).
- **CLI capabilities:** `kazix-cli` uses AcidCat (`Hebilicious/acidcat` `packages/core-rust`) for capability definitions and JSON verdicts.
- **Config:** Supports `kazix.pkl` (evaluated via `pkl eval -f json` into the canonical config schema) and `kazix.json` (zero-Pkl fallback).
- **Release modes:** Both `authored` (agent-written narrative releases in `.kazix/releases/<version>/release.md` or `.kazix/releases/<pkg>/<version>/release.md`, synced to per-package `CHANGELOG.md`) and `deterministic` (generated directly from `.kazix/notes/*.json`) are first-class and configurable.
- **Unversioned/tooling notes:** Never trigger a release alone; fold into an `Internal` section on the next package release, then consume.
- **Hosted GitHub App (`kazix-app`):** Cloudflare Worker installed once on `All repositories`, strictly file-gated on repo-committed `kazix.pkl` / `kazix.json` (zero per-repo secrets, zero per-repo GitHub UI clicks).
- **Extraction reference:** Original TypeScript implementation and Gherkin feature tests live in `/home/heb/GitHub/bdo-bartering/tools/kazix`.

## Toolchain
- **proto installs tools (`.prototools`); Moon runs every script, check, and tool (`moon run <project>:<task>`).** Never install dev toolchains outside proto.
- **Write repository scripts in Nushell (`.nu`, pinned in `.prototools`) instead of bash whenever possible**, and run every script through Moon (`moon run <project>:<task>`).
- Rust: pinned in `.prototools` and `rust-toolchain.toml`. Never set `CARGO_TARGET_DIR` or `--target-dir`; use Cargo profiles (`--profile <name>`) inside the managed `target/`.
- Every code project has a `moon.yml` and a `README.md`.
- Cloudflare Workers (`crates/kazix-app`): deploy and inspect locally with signed-in `wrangler` / `cf` CLIs.

## Worktrees and branches
- Every session works in its own worktree (`.worktrees/<branch>`) on its own branch.
- The main worktree (`/home/heb/GitHub/kazix`) always stays clean.

## Branches and pull requests
- The repository is `Hebilicious/kazix`, **public** (GitHub Actions CI is free: run full checks in CI, and run focused tests locally while working). Never work directly on `main` once the repository is pushed: every change reaches it through a pull request, squash-merged, with the pull request title as the commit on `main`.
- Each session gets its own worktree (`.worktrees/<branch>`) created from an up-to-date `main`. **One issue = one branch and one pull request** (aligned with `quadratique/SKILL.md`). When working on multiple issues in one session, create a new branch for each issue — stacked with `gh-stack` if dependent, or from `main` if independent — rather than growing one pull request across unrelated issues. When you start a subagent, tell it which branch and worktree it uses.
- **Stack large or layered work with `gh stack`** ([`.agents/skills/gh-stack/SKILL.md`](.agents/skills/gh-stack/SKILL.md)): when a change is too large for one pull request, or splits into dependent layers a reviewer can read one at a time, create one branch and one pull request per layer in one worktree. Keep layers up to date by merging up, never rebasing.
- A branch that starts from another unmerged branch is a layer of a stack: use `gh stack`. **Never open a pull request to `main` that holds the commits of another open pull request.**
- Push the branch and open the pull request (`gh pr create --base main --head <branch>`, or `--base <branch below>` for a stack layer) before the first handoff; its body states the evidence. Link stacked pull requests on GitHub with `gh stack link`. Every handoff gives the clickable pull request URL.
- Merge only after the user accepts the work, or when the user's current message says to merge without review (`implement`, `integrate`). Merge a stack with `gh stack merge <top pull request> --yes --squash`.
- **"Merge" is atomic:** it means the work is on `main` both locally and on `origin`, and CI is green on `main` after the merge. Merge the pull request and update the main checkout (`git -C /home/heb/GitHub/kazix pull --ff-only origin main`) in one step — never stop halfway, and check that `main` and `origin/main` point to the same commit before reporting a merge as done. When the pull refuses, stop and tell the user. Remove the worktree once its last pull request is merged.

## Git
- Commit each finished change on its own; don't leave work uncommitted at the end of a task.

## Projects
- Every project (every directory with a `moon.yml`) has a `README.md`: a high-level overview and practical guide to what you can do with the project, plus intent, boundaries, and design choices that the code cannot state directly.
- Keep one source of truth for modules and tasks: never enumerate a project's modules or mirror `moon.yml` as a task reference in a `README.md` (name only the entry commands a newcomer needs). Document tasks with `description` in `moon.yml` (`moon project <id>`, `moon task <id>:<task>`), and when a module's role or rationale needs prose, colocate it as a top-level multiline comment in that module.

## Skills
The skills are in [`.agents/skills`](.agents/skills); `.claude/skills` links to it, so every harness offers each one from its description.

- Any change that will be merged uses `implement`, at every step of that task; merging uses `integrate`; a pull request body uses `pr`; a change split across several pull requests uses `gh-stack`.
- Behaviour whose outcome depends on both state and an event uses `model-with-state-machines`; a machine that must never reach a bad state is checked with `statechart`.
- Any task that touches tests or evidence uses `testing`.
- Questioning a plan with the user, with decisions recorded as ADRs, uses `grill-with-docs`.
- Agent-facing prose (skills, this file) uses `writing-for-agents`; prose a human reads uses `unslop`.
- The `principle-*` skills are not offered automatically: read a principle's `SKILL.md` by its path before you cite it.
- `principle-never-block-on-the-human` covers reversible work inside a task. It never covers a merge, which waits for the user's acceptance.

## Temporary files
- Put scratch files in `.tmp/` at the repo root (git-ignored) and delete only the paths you created when done.

We use Quadratique for issues: every task is an issue there. Use the `quadratique` skill (`.agents/skills/quadratique/SKILL.md`) for anything about tasks.
