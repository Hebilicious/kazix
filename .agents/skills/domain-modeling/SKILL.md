---
name: domain-modeling
description: Build and sharpen a project's domain model. Use when discussing Kazix's domain vocabulary, writing or editing a glossary in a PRD or spec, or recording an owner's decision as an ADR.
---

# Domain Modeling

Actively build and sharpen the project's domain model as you design. This is the *active* discipline: challenging terms, inventing edge-case scenarios, and writing the vocabulary and decisions down the moment they crystallise. (Merely *reading* the vocabulary is not this skill: that's a one-line habit any skill can do. This skill is for when you're changing the model, not just consuming it.)

## File structure

The repository has no single glossary. Each kind of word lives with its source of truth:

```
/
├── crates/                ← Rust workspace crates (`kazix-core`, `kazix-cli`, `kazix-app`)
├── pkl/                   ← canonical Pkl config schema and presets
├── prd/                   ← optional product requirements and domain glossary
└── context/
    └── decisions/         ← the owner's decisions, one dated ADR per file
```

`AGENTS.md` makes code, specs (`pkl/`, `crates/*/README.md`), and `README.md` the source of truth: change them first, and everything else follows.

## During the session

### Challenge against the vocabulary

When the user uses a term that conflicts with the existing language, call it out immediately: a term in `pkl/`, a crate's README, or a PRD glossary. "Kazix defines 'note' as X, but you seem to mean Y. Which is it?"

### Sharpen fuzzy language

When the user uses vague or overloaded terms, propose a precise canonical term. "You're saying 'task': do you mean the Quadratique issue or the claim on it? Those are different things."

### Discuss concrete scenarios

When domain relationships are being discussed, stress-test them with specific scenarios. Invent scenarios that probe edge cases and force the user to be precise about the boundaries between concepts.

### Cross-reference with code

When the user states how something works, check whether the code agrees. If you find a contradiction, surface it: "Your code releases a claim when its worktree is removed, but you just said a claim only ends when the issue closes. Which is right?"

### Update the vocabulary inline

When a term is resolved, write it down right there, in the same change, where it lives. Don't batch these up: capture them as they happen.

- A domain or product term: the glossary section of its PRD under `prd/`, in the format of [GLOSSARY-FORMAT.md](./GLOSSARY-FORMAT.md), or the owning schema/README.

A glossary section should be totally devoid of implementation details. Do not treat it as a spec, a scratch pad, or a repository for implementation decisions. It is a glossary and nothing else.

### Offer decisions sparingly

Only offer to record a decision when all three are true:

1. **Hard to reverse**: the cost of changing your mind later is meaningful
2. **Surprising without context**: a future reader will wonder "why did they do it this way?"
3. **The result of a real trade-off**: there were genuine alternatives and you picked one for specific reasons

If any of the three is missing, skip it. Never create an ADR unasked: you may offer an ADR in chat when all three hold, and write a file in `context/decisions/` only after the owner explicitly says yes, in the format of [ADR-FORMAT.md](./ADR-FORMAT.md). Every living ADR on `main` must be directly reviewed by the owner (via PR diff review or explicit approval in chat). Record **why** the decision was made and what alternatives were rejected; never duplicate code or specs, and never write commit logs, benchmark scoreboards, WIP branch diaries, or incident post-mortems.
