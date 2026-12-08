---
name: statechart
description: "Check a TLA+ model of a system that moves between states, such as a product flow, a protocol, or a service, using Rust's everystate, and draw it as a Mermaid statechart. Use for /statechart, or to show a bug as a path through states."
---

# Statechart

Check a TLA+ model with `everystate` (a native Rust TLC-compatible model checker with zero Java dependency) and present the reachable behavior or counterexample as a Mermaid `stateDiagram-v2` in the reader's words.

## Run

Put scratch specs under `.tmp/` (never commit throwaway specs). Write `SPEC.tla` and `SPEC.cfg`, then run:

```sh
everystate SPEC.tla
```

If `everystate` is not yet installed in `~/.cargo/bin`, install the pinned native binary once via Moon:

```sh
moon run kazix:install-everystate
```

Common flags (TLC-compatible):

- `-config FILE` — config file (default: `SPEC.cfg`).
- `-json` — print a single JSON object (`status`, `name`, `generated`, `distinct`, `depth`, and `trace` as `[{action, state}, ...]`).
- `-deadlock` — skip deadlock checks when terminal states have no outgoing step.
- `-workers N|auto` — multi-threaded BFS (`auto` uses one worker per core).
- `-dump dot,actionlabels FILE` — write the reachable state graph in Graphviz DOT with action names on edges.
- `-simulate [num=N]` (with optional `-depth N`, `-seed N`) — random simulation for large state spaces (with `-json`, defaults to `num=1000`).
- `everystate conform -trace TRACE.jsonl SPEC.tla` — verify a recorded JSONL/JSON execution trace of the real system conforms to the spec (exit `0` conforms, `20` does not; see `everystate conform -help`).
- `everystate pcal FILE.tla` / `--check` — translate or check a PlusCal algorithm.

Exit codes: `0` ok, `10` assumption, `11` deadlock, `12` invariant/safety, `13` liveness, `20` conform mismatch, `150` parse error, `151` config error.

## Write the spec

- Encode every rule the reader cares about as an `INVARIANT` (or temporal `PROPERTY`). If the model lacks a variable needed to express a rule, add it. Never weaken an invariant to make a check pass.
- Write `Next` as a disjunction of named actions (`PressPlay \/ PressStop`) so traces and DOT dumps label every step with its action name.
- Keep constants small or bound the search with `CONSTRAINT` so BFS finishes quickly.
- For intentional terminal states, either pass `-deadlock` or add a stuttering action (`Done == phase \in {"paid", "failed"} /\ UNCHANGED vars`) to `Next`.

## Draw the Mermaid statechart

Turn the spec, `-dump dot,actionlabels` output, or `-json` counterexample `trace` into a concise `stateDiagram-v2` code block in the reader's words:

- Label states by what the reader observes (`Paying`, `Lease held`), not raw variable names.
- Label arrows by what happens (`press play`, `connect fails`), not code identifiers.
- Aim for ~20 arrows or fewer: collapse equivalent states and omit irrelevant resets, while keeping every state on a counterexample path intact.
- Highlight states that violate an invariant (for example with `classDef breaks fill:#ffecee,stroke:#e72e3b,color:#cd2834` and `class BadState breaks`).

## Hand off

Show the Mermaid `stateDiagram-v2` block and, for each failing rule, give one line with the rule name, what it means in plain words, and the shortest step-by-step path from `-json`. State what the model leaves out and give the exact `everystate ...` command that reproduces the run.

When the model describes existing code, replay every counterexample path against the real code (test, live repro, or `everystate conform -trace`). If the bug does not occur in code, treat the model as wrong until proven otherwise.
