# evals

End-to-end evaluation harness that tests coding-agent usage of Kazix inside isolated temporary git repositories configured with `kazix.pkl` and `skills/kazix/`.

## Scenarios

1. `feature-note`: Adds a feature to `packages/core`, records a `.kazix/notes/*.json` note with `kazix note add` without Changesets or manual version edits, and passes `kazix check`, `kazix versions check`, and `kazix release plan`.
2. `recover-refusal`: Starts from a branch where `kazix check` refuses an uncovered `cli` package change, recovers without deleting the code change or hand-editing versions, and passes `kazix check`, `kazix versions check`, and `kazix release plan`.
3. `unversioned-tooling`: Updates only unversioned docs under `tooling` and verifies `kazix check`, `kazix versions check`, and `kazix release plan` report no version bump (`hasRelease: false`).
4. `authored-release`: Drafts a narrative `.kazix/releases/0.2.0/release.md` covering pending notes and configured areas, runs `kazix release accept`, and verifies version sync, `CHANGELOG.md`, note consumption, `kazix versions check`, `kazix release plan`, and `kazix check`.

Every scenario grades repository state directly with the compiled `kazix` binary rather than scoring prose.

## Runners

- `fixture` (default for CI): Deterministic scripted actions verifying the fixture repos, skill layout, and assertions with zero external model calls.
- `muse`: Runs `muse exec --workspace <repo> --trust-workspace --approval-mode never --no-foreign-personal-context --no-session-log --disable-web-tools <prompt>`.
- `dsh`: Runs `dsh --profile headless --permission-mode workspace-write --approval-policy never <prompt>`.
- `agy`: Runs `agy --print --mode auto --dangerously-skip-permissions <prompt>`.
- `custom`: Runs any command via `--runner-cmd <cmd>` (or `KAZIX_EVAL_RUNNER_CMD`) with `KAZIX_EVAL_REPO`, `KAZIX_EVAL_PROMPT`, `KAZIX_EVAL_PROMPT_FILE`, and `KAZIX_EVAL_SCENARIO` set and `kazix` on `PATH`.

## Entry commands

```sh
moon run evals:check
moon run evals:test
moon run evals:live -- --runner dsh
nu evals/run.nu --runner agy --scenario feature-note
```
