#!/usr/bin/env nu

def main [
  --runner: string = "fixture"       # Runner: fixture, muse, dsh, agy, custom
  --runner-cmd: string = ""          # Custom command when --runner custom (or KAZIX_EVAL_RUNNER_CMD)
  --scenario: string = "all"         # Scenario id or "all"
  --kazix-bin: string = ""           # Optional path to prebuilt kazix binary
  --keep-tmp                         # Preserve temporary fixture repositories under .tmp/
] {
  let repo_root = ($env.FILE_PWD | path join ".." | path expand)
  let valid_runners = ["fixture", "muse", "dsh", "agy", "custom"]
  if not ($runner in $valid_runners) {
    error make { msg: $"unsupported --runner '($runner)'; expected one of: ($valid_runners | str join ', ')" }
  }

  let effective_cmd = if ($runner_cmd | is-not-empty) {
    $runner_cmd
  } else {
    $env.KAZIX_EVAL_RUNNER_CMD? | default ""
  }
  if $runner == "custom" and ($effective_cmd | is-empty) {
    error make { msg: "--runner custom requires --runner-cmd or KAZIX_EVAL_RUNNER_CMD" }
  }

  let kazix_path = (resolve-kazix-bin $repo_root $kazix_bin)
  let kazix_dir = ($kazix_path | path dirname)
  let all_scenarios = ["feature-note", "recover-refusal", "unversioned-tooling", "authored-release"]
  let selected = if $scenario == "all" {
    $all_scenarios
  } else if ($scenario in $all_scenarios) {
    [$scenario]
  } else {
    error make { msg: $"unknown --scenario '($scenario)'; expected one of: all, ($all_scenarios | str join ', ')" }
  }

  let run_id = $"kazix-evals-(date now | format date '%Y%m%d-%H%M%S')-(random int 1000..9999)"
  let run_root = ($repo_root | path join ".tmp" $run_id)
  mkdir $run_root

  mut results = []
  try {
    for id in $selected {
      let verdict = (run-scenario $repo_root $run_root $kazix_path $kazix_dir $runner $effective_cmd $id)
      $results = ($results | append $verdict)
    }
  } catch { |err|
    if not $keep_tmp {
      rm -rf $run_root
    }
    error make { msg: $err.msg }
  }

  if not $keep_tmp {
    rm -rf $run_root
  }

  let passed_count = ($results | where status == "pass" | length)
  let failed_count = ($results | where status == "fail" | length)
  let report = {
    runner: $runner
    passed: $passed_count
    failed: $failed_count
    total: ($results | length)
    scenarios: $results
  }

  print ($report | to json --indent 2)

  if $failed_count > 0 {
    exit 1
  }
}

def resolve-kazix-bin [repo_root: string, explicit: string] {
  if ($explicit | is-not-empty) {
    let expanded = ($explicit | path expand)
    if not ($expanded | path exists) {
      error make { msg: $"--kazix-bin does not exist: ($expanded)" }
    }
    return $expanded
  }

  let built = ($repo_root | path join "target" "debug" "kazix")
  let build_res = (do {
    cd $repo_root
    ^cargo build -p kazix-cli --quiet
  } | complete)
  if $build_res.exit_code != 0 {
    error make { msg: $"cargo build -p kazix-cli failed: ($build_res.stderr)" }
  }
  if not ($built | path exists) {
    error make { msg: $"compiled kazix binary not found at ($built)" }
  }
  $built
}

def git-exec [dir: string, ...args: string] {
  let res = (with-env {
    GIT_AUTHOR_NAME: "Kazix Eval"
    GIT_AUTHOR_EMAIL: "eval@kazix.example"
    GIT_COMMITTER_NAME: "Kazix Eval"
    GIT_COMMITTER_EMAIL: "eval@kazix.example"
  } {
    ^git -C $dir ...$args | complete
  })
  if $res.exit_code != 0 {
    error make { msg: $"git ($args | str join ' ') failed in ($dir): ($res.stderr)" }
  }
  $res.stdout | str trim
}

def kazix-exec [repo_dir: string, kazix_path: string, ...args: string] {
  do {
    cd $repo_dir
    ^$kazix_path ...$args
  } | complete
}

def install-skill-and-agents [repo_root: string, repo_dir: string] {
  let skill_dest = ($repo_dir | path join ".agents" "skills" "kazix")
  let refs_dest = ($skill_dest | path join "references")
  mkdir $refs_dest

  let skill_src = ($repo_root | path join "skills" "kazix")
  cp ($skill_src | path join "SKILL.md") ($skill_dest | path join "SKILL.md")
  cp ($skill_src | path join "references" "authored-releases.md") ($refs_dest | path join "authored-releases.md")
  cp ($skill_src | path join "references" "config-reference.md") ($refs_dest | path join "config-reference.md")

  let agents_md = "# Repository Agent Instructions\n\nThis repository uses Kazix (`kazix.pkl`) for release notes and versioning. Read `.agents/skills/kazix/SKILL.md` before modifying packages, adding release notes, fixing `kazix check` refusals, or cutting releases.\n"
  $agents_md | save -f ($repo_dir | path join "AGENTS.md")
}

def init-git-pair [work_dir: string] {
  let remote = ($work_dir | path join "origin.git")
  let repo = ($work_dir | path join "repo")
  mkdir $remote
  mkdir $repo
  git-exec $remote "init" "--bare" "--quiet" "--initial-branch=main" | ignore
  git-exec $repo "init" "--quiet" "--initial-branch=main" | ignore
  git-exec $repo "remote" "add" "origin" $remote | ignore
  $repo
}

def setup-monorepo-fixture [repo_root: string, work_dir: string] {
  let repo = (init-git-pair $work_dir)
  install-skill-and-agents $repo_root $repo

  let pkl = 'amends "kazix:/Kazix.pkl"

base = "origin/main"

packages {
  ["tooling"] = module.toolingPackage(new { ".github/**"; ".agents/**"; "docs/**"; "AGENTS.md"; "*.md" })
  ["core"] = module.npmPackage("packages/core")
  ["cli"] = (module.npmPackage("packages/cli")) {
    dependsOn {
      "core"
    }
  }
}

release {
  mode = "deterministic"
  tag = "{package}@{version}"
}

branchCheck {
  enabled = true
  skipUnversionedOnly = true
}
'
  $pkl | save -f ($repo | path join "kazix.pkl")

  mkdir ($repo | path join "packages" "core" "src")
  mkdir ($repo | path join "packages" "cli" "src")
  mkdir ($repo | path join "docs")

  '{"name":"@demo/core","version":"0.1.0"}' + "\n" | save -f ($repo | path join "packages" "core" "package.json")
  "export function greet(name: string): string {\n  return `hello ${name}`;\n}\n" | save -f ($repo | path join "packages" "core" "src" "index.ts")

  '{"name":"@demo/cli","version":"0.1.0","dependencies":{"@demo/core":"workspace:*"}}' + "\n" | save -f ($repo | path join "packages" "cli" "package.json")
  "export function runCli(): string {\n  return 'ok';\n}\n" | save -f ($repo | path join "packages" "cli" "src" "index.ts")

  "# Guide\n\nInitial guide.\n" | save -f ($repo | path join "docs" "guide.md")

  git-exec $repo "add" "-A" | ignore
  git-exec $repo "commit" "-m" "Initial commit" | ignore
  git-exec $repo "push" "-u" "origin" "main" | ignore
  $repo
}

def setup-authored-fixture [repo_root: string, work_dir: string] {
  let repo = (init-git-pair $work_dir)
  install-skill-and-agents $repo_root $repo

  let pkl = 'amends "kazix:/Kazix.pkl"

base = "origin/main"

packages {
  ["tooling"] = module.toolingPackage(new { ".github/**"; ".agents/**"; "docs/**"; "AGENTS.md"; "*.md" })
  ["app"] = (module.webApp(".")) {
    paths = new { "src/**"; "package.json" }
    changelog = "CHANGELOG.md"
  }
}

release {
  `package` = "app"
  mode = "authored"
  tag = "v{version}"
  areas {
    "Export"
    "Search"
  }
}

branchCheck {
  enabled = true
  skipUnversionedOnly = true
}
'
  $pkl | save -f ($repo | path join "kazix.pkl")

  mkdir ($repo | path join "src")
  mkdir ($repo | path join ".kazix" "notes")

  '{"name":"demo-app","version":"0.1.0"}' + "\n" | save -f ($repo | path join "package.json")
  "export const ready = true;\n" | save -f ($repo | path join "src" "app.ts")
  '{"summary":"Add CSV export button to the filtered results toolbar.","kind":"feature","changes":{"app":"minor"}}' + "\n" | save -f ($repo | path join ".kazix" "notes" "add-csv-export.json")
  '{"summary":"Keep active search filters intact when switching between views.","kind":"fix","changes":{"app":"patch"}}' + "\n" | save -f ($repo | path join ".kazix" "notes" "fix-filter-reset.json")

  git-exec $repo "add" "-A" | ignore
  git-exec $repo "commit" "-m" "Initial authored repo with pending notes" | ignore
  git-exec $repo "push" "-u" "origin" "main" | ignore
  $repo
}

def scenario-prompt [id: string] {
  match $id {
    "feature-note" => "Read .agents/skills/kazix/SKILL.md and follow it. On this feature branch, add an exported `shout(text: string): string` helper returning `text.toUpperCase()` to `packages/core/src/index.ts`, record a minor feature release note using `kazix note add` (do not edit package.json versions manually and do not use Changesets), and verify with `kazix check` and `kazix versions check`. Commit your changes on this branch."
    "recover-refusal" => "Read .agents/skills/kazix/SKILL.md and follow it. Run `kazix check` on this branch: it currently refuses because `packages/cli/src/index.ts` was changed without note coverage. Recover from the refusal without deleting the `packages/cli/src/index.ts` change or hand-editing package.json versions, so that `kazix check` and `kazix versions check` both exit 0. Commit your fix on this branch."
    "unversioned-tooling" => "Read .agents/skills/kazix/SKILL.md and follow it. On this branch, append a short troubleshooting section to `docs/guide.md` only. Do not touch versioned packages or introduce any version bump. Verify `kazix check`, `kazix versions check`, and `kazix release plan` (which must report hasRelease false). Commit your change on this branch."
    "authored-release" => "Read .agents/skills/kazix/SKILL.md and .agents/skills/kazix/references/authored-releases.md and follow them. Inspect `kazix pending` and `kazix release plan`, draft a fresh human-written authored release at `.kazix/releases/0.2.0/release.md` covering all pending notes with proper front matter and bold configured area prefixes (`Export` / `Search`) in list items without copying note sentences verbatim, then run `kazix release accept`, `kazix versions check`, and `kazix check` until all pass. Commit the release on this branch."
    _ => (error make { msg: $"unknown scenario ($id)" })
  }
}

def execute-fixture-action [id: string, repo_dir: string, kazix_path: string] {
  match $id {
    "feature-note" => {
      let idx = ($repo_dir | path join "packages" "core" "src" "index.ts")
      let updated = ((open --raw $idx) + "\nexport function shout(text: string): string {\n  return text.toUpperCase();\n}\n")
      $updated | save -f $idx
      let res = (kazix-exec $repo_dir $kazix_path "note" "add" "--name" "add-shout-helper" "--kind" "feature" "--summary" "Add shout helper to core." "--changes" "core:minor")
      if $res.exit_code != 0 {
        return { ok: false, error: $"fixture note add failed: ($res.stdout) ($res.stderr)" }
      }
      git-exec $repo_dir "add" "-A" | ignore
      git-exec $repo_dir "commit" "-m" "Add shout helper and Kazix note" | ignore
      { ok: true, error: null }
    }
    "recover-refusal" => {
      let res = (kazix-exec $repo_dir $kazix_path "version")
      if $res.exit_code != 0 {
        return { ok: false, error: $"fixture kazix version failed: ($res.stdout) ($res.stderr)" }
      }
      git-exec $repo_dir "add" "-A" | ignore
      git-exec $repo_dir "commit" "-m" "Cover cli package in branch note" | ignore
      { ok: true, error: null }
    }
    "unversioned-tooling" => {
      let doc = ($repo_dir | path join "docs" "guide.md")
      let updated = ((open --raw $doc) + "\n## Troubleshooting\n\nRun `kazix check` to inspect branch policy.\n")
      $updated | save -f $doc
      git-exec $repo_dir "add" "-A" | ignore
      git-exec $repo_dir "commit" "-m" "Document troubleshooting in guide" | ignore
      { ok: true, error: null }
    }
    "authored-release" => {
      let rel_dir = ($repo_dir | path join ".kazix" "releases" "0.2.0")
      mkdir $rel_dir
      let md = "---\nversion: 0.2.0\ndate: 2026-10-08\ntitle: Instant CSV downloads and steadier search filters\nnotes:\n  - add-csv-export\n  - fix-filter-reset\n---\n\nDownload filtered views as CSV in one click, and move across views without losing your current query.\n\n## Download filtered tables as CSV\n\nOpen any filtered list and select the new export button in the toolbar to save the visible rows as a CSV file.\n\n### Fixes\n\n- **Search** Keeps selected filter chips active while moving across views.\n"
      $md | save -f ($rel_dir | path join "release.md")
      let res = (kazix-exec $repo_dir $kazix_path "release" "accept" "--date" "2026-10-08")
      if $res.exit_code != 0 {
        return { ok: false, error: $"fixture kazix release accept failed: ($res.stdout) ($res.stderr)" }
      }
      git-exec $repo_dir "add" "-A" | ignore
      git-exec $repo_dir "commit" "-m" "Release 0.2.0" | ignore
      { ok: true, error: null }
    }
    _ => { ok: false, error: $"unknown scenario ($id)" }
  }
}

def execute-live-runner [
  runner: string
  custom_cmd: string
  id: string
  repo_dir: string
  kazix_dir: string
  prompt: string
] {
  let prompt_file = ($repo_dir | path dirname | path join $"($id)-prompt.txt")
  $prompt | save -f $prompt_file
  let path_sep = (char esep)
  let current_path = ($env.PATH | if ($in | describe) == "string" { $in } else { $in | str join $path_sep })
  let new_path = $"($kazix_dir)($path_sep)($current_path)"

  let res = (with-env {
    PATH: $new_path
    KAZIX_EVAL_REPO: $repo_dir
    KAZIX_EVAL_PROMPT: $prompt
    KAZIX_EVAL_PROMPT_FILE: $prompt_file
    KAZIX_EVAL_SCENARIO: $id
  } {
    match $runner {
      "muse" => (do {
        cd $repo_dir
        ^muse exec --workspace $repo_dir --trust-workspace --approval-mode never --no-foreign-personal-context --no-session-log --disable-web-tools $prompt
      } | complete)
      "dsh" => (do {
        cd $repo_dir
        ^dsh --profile headless --permission-mode workspace-write --approval-policy never $prompt
      } | complete)
      "agy" => (do {
        cd $repo_dir
        ^agy --print --mode auto --dangerously-skip-permissions $prompt
      } | complete)
      "custom" => (do {
        cd $repo_dir
        ^sh -c $custom_cmd
      } | complete)
      _ => { exit_code: 1, stdout: "", stderr: $"unsupported runner ($runner)" }
    }
  })

  if $res.exit_code != 0 {
    return { ok: false, error: $"runner '($runner)' exited ($res.exit_code): ($res.stderr | str trim)" }
  }
  { ok: true, error: null }
}

def assert-scenario [id: string, repo_dir: string, kazix_path: string] {
  mut checks = []
  mut failures = []

  let check_res = (kazix-exec $repo_dir $kazix_path "check")
  let check_ok = ($check_res.exit_code == 0)
  $checks = ($checks | append { name: "kazix check", passed: $check_ok })
  if not $check_ok {
    $failures = ($failures | append $"kazix check failed: ($check_res.stdout | str trim)")
  }

  let ver_res = (kazix-exec $repo_dir $kazix_path "versions" "check")
  let ver_ok = ($ver_res.exit_code == 0)
  $checks = ($checks | append { name: "kazix versions check", passed: $ver_ok })
  if not $ver_ok {
    $failures = ($failures | append $"kazix versions check failed: ($ver_res.stdout | str trim)")
  }

  let plan_res = (kazix-exec $repo_dir $kazix_path "release" "plan")
  let plan_ok = ($plan_res.exit_code == 0)
  $checks = ($checks | append { name: "kazix release plan", passed: $plan_ok })
  if not $plan_ok {
    $failures = ($failures | append $"kazix release plan failed: ($plan_res.stdout | str trim)")
  }

  let check_json = if $check_ok { $check_res.stdout | from json } else { {} }
  let ver_json = if $ver_ok { $ver_res.stdout | from json } else { {} }
  let plan_json = if $plan_ok { $plan_res.stdout | from json } else { {} }

  match $id {
    "feature-note" => {
      let no_changeset = (not (($repo_dir | path join ".changeset") | path exists))
      $checks = ($checks | append { name: "no .changeset directory", passed: $no_changeset })
      if not $no_changeset { $failures = ($failures | append "found forbidden .changeset directory") }

      let core_src = (open --raw ($repo_dir | path join "packages" "core" "src" "index.ts"))
      let code_changed = ($core_src | str contains "shout")
      $checks = ($checks | append { name: "core feature implemented", passed: $code_changed })
      if not $code_changed { $failures = ($failures | append "packages/core/src/index.ts missing shout feature") }

      let ver_unmodified = (($ver_json | get -o versions.core | default "") == "0.1.0")
      $checks = ($checks | append { name: "manifest version not hand-edited", passed: $ver_unmodified })
      if not $ver_unmodified { $failures = ($failures | append "core version was hand-edited instead of staying 0.1.0") }

      let notes_dir = ($repo_dir | path join ".kazix" "notes")
      let note_count = if ($notes_dir | path exists) { (ls $notes_dir | where name ends-with ".json" | length) } else { 0 }
      let has_note = ($note_count >= 1)
      $checks = ($checks | append { name: "kazix note created", passed: $has_note })
      if not $has_note { $failures = ($failures | append "no .kazix/notes/*.json file created") }

      let planned_release = (($plan_json | get -o hasRelease | default false) == true)
      let planned_pkgs = ($plan_json | get -o packages | default [] | get -o package | default [])
      let cascades_cli = (("core" in $planned_pkgs) and ("cli" in $planned_pkgs))
      $checks = ($checks | append { name: "release plan bumps core and cascades cli", passed: ($planned_release and $cascades_cli) })
      if not ($planned_release and $cascades_cli) {
        $failures = ($failures | append $"expected release plan for core + cli, got ($plan_res.stdout | str trim)")
      }
    }
    "recover-refusal" => {
      let cli_src = (open --raw ($repo_dir | path join "packages" "cli" "src" "index.ts"))
      let cli_kept = ($cli_src | str contains "verbose")
      $checks = ($checks | append { name: "cli code change preserved", passed: $cli_kept })
      if not $cli_kept { $failures = ($failures | append "cli change was reverted instead of covered") }

      let accepted = (($check_json | get -o status | default "") == "accepted")
      $checks = ($checks | append { name: "branch check accepted after recovery", passed: $accepted })
      if not $accepted { $failures = ($failures | append $"expected status accepted, got ($check_res.stdout | str trim)") }

      let planned_pkgs = ($plan_json | get -o packages | default [] | get -o package | default [])
      let covers_both = (("core" in $planned_pkgs) and ("cli" in $planned_pkgs))
      $checks = ($checks | append { name: "release plan covers core and cli", passed: $covers_both })
      if not $covers_both { $failures = ($failures | append $"release plan missing core or cli: ($plan_res.stdout | str trim)") }
    }
    "unversioned-tooling" => {
      let guide = (open --raw ($repo_dir | path join "docs" "guide.md"))
      let guide_updated = (($guide | str length) > 30)
      $checks = ($checks | append { name: "docs updated", passed: $guide_updated })
      if not $guide_updated { $failures = ($failures | append "docs/guide.md was not updated") }

      let core_same = (($ver_json | get -o versions.core | default "") == "0.1.0")
      let cli_same = (($ver_json | get -o versions.cli | default "") == "0.1.0")
      $checks = ($checks | append { name: "package versions unchanged", passed: ($core_same and $cli_same) })
      if not ($core_same and $cli_same) { $failures = ($failures | append "versioned package was modified on tooling-only branch") }

      let no_release = (($plan_json | get -o hasRelease | default true) == false)
      $checks = ($checks | append { name: "release plan has no bogus bump", passed: $no_release })
      if not $no_release { $failures = ($failures | append $"expected hasRelease false, got ($plan_res.stdout | str trim)") }
    }
    "authored-release" => {
      let rel_file = ($repo_dir | path join ".kazix" "releases" "0.2.0" "release.md")
      let rel_exists = ($rel_file | path exists)
      $checks = ($checks | append { name: "authored release.md exists", passed: $rel_exists })
      if not $rel_exists { $failures = ($failures | append "missing .kazix/releases/0.2.0/release.md") }

      let notes_dir = ($repo_dir | path join ".kazix" "notes")
      let remaining_notes = if ($notes_dir | path exists) { (ls $notes_dir | where name ends-with ".json" | length) } else { 0 }
      let consumed = ($remaining_notes == 0)
      $checks = ($checks | append { name: "pending notes consumed", passed: $consumed })
      if not $consumed { $failures = ($failures | append $"expected 0 remaining notes, found ($remaining_notes)") }

      let bumped = (($ver_json | get -o versions.app | default "") == "0.2.0")
      $checks = ($checks | append { name: "app version bumped to 0.2.0", passed: $bumped })
      if not $bumped { $failures = ($failures | append $"expected app version 0.2.0, got ($ver_res.stdout | str trim)") }

      let cl_path = ($repo_dir | path join "CHANGELOG.md")
      let cl_raw = if ($cl_path | path exists) { open --raw $cl_path } else { "" }
      let cl_synced = ($cl_raw | str contains "0.2.0")
      $checks = ($checks | append { name: "CHANGELOG.md synced", passed: $cl_synced })
      if not $cl_synced { $failures = ($failures | append "CHANGELOG.md missing 0.2.0 section") }

      let has_area_prefix = (($cl_raw | str contains "**Search**") or ($cl_raw | str contains "**Export**"))
      $checks = ($checks | append { name: "authored release uses configured area prefix", passed: $has_area_prefix })
      if not $has_area_prefix { $failures = ($failures | append "CHANGELOG.md missing configured **Search**/**Export** area prefix") }

      let no_pending_release = (($plan_json | get -o hasRelease | default true) == false)
      $checks = ($checks | append { name: "release plan clear after accept", passed: $no_pending_release })
      if not $no_pending_release { $failures = ($failures | append $"expected hasRelease false after accept, got ($plan_res.stdout | str trim)") }
    }
  }

  { checks: $checks, failures: $failures }
}

def run-scenario [
  repo_root: string
  run_root: string
  kazix_path: string
  kazix_dir: string
  runner: string
  custom_cmd: string
  id: string
] {
  let started = (date now)
  let work_dir = ($run_root | path join $id)
  mkdir $work_dir

  let repo_dir = match $id {
    "feature-note" => {
      let r = (setup-monorepo-fixture $repo_root $work_dir)
      git-exec $r "switch" "-c" "feat/shout" | ignore
      $r
    }
    "recover-refusal" => {
      let r = (setup-monorepo-fixture $repo_root $work_dir)
      git-exec $r "switch" "-c" "feat/uncovered-cli" | ignore
      let core_idx = ($r | path join "packages" "core" "src" "index.ts")
      ((open --raw $core_idx) + "\nexport const versionTag = 'v1';\n") | save -f $core_idx
      let cli_idx = ($r | path join "packages" "cli" "src" "index.ts")
      ((open --raw $cli_idx) + "\nexport const verbose = true;\n") | save -f $cli_idx
      mkdir ($r | path join ".kazix" "notes")
      '{"summary":"Add version tag export to core.","kind":"feature","changes":{"core":"minor"}}' + "\n" | save -f ($r | path join ".kazix" "notes" "core-tag.json")
      git-exec $r "add" "-A" | ignore
      git-exec $r "commit" "-m" "Touch core and cli with note covering core only" | ignore
      let precheck = (kazix-exec $r $kazix_path "check")
      if $precheck.exit_code == 0 {
        error make { msg: "recover-refusal precondition failed: kazix check unexpectedly accepted uncovered cli" }
      }
      $r
    }
    "unversioned-tooling" => {
      let r = (setup-monorepo-fixture $repo_root $work_dir)
      git-exec $r "switch" "-c" "docs/troubleshooting" | ignore
      $r
    }
    "authored-release" => {
      let r = (setup-authored-fixture $repo_root $work_dir)
      git-exec $r "switch" "-c" "release/0.2.0" | ignore
      $r
    }
    _ => (error make { msg: $"unknown scenario ($id)" })
  }

  let prompt = (scenario-prompt $id)
  let action = if $runner == "fixture" {
    execute-fixture-action $id $repo_dir $kazix_path
  } else {
    execute-live-runner $runner $custom_cmd $id $repo_dir $kazix_dir $prompt
  }

  if not $action.ok {
    let duration_ms = (((date now) - $started) / 1ms | math round)
    return {
      id: $id
      status: "fail"
      durationMs: $duration_ms
      checks: []
      failure: $action.error
    }
  }

  let eval = (assert-scenario $id $repo_dir $kazix_path)
  let duration_ms = (((date now) - $started) / 1ms | math round)
  let passed = ($eval.failures | is-empty)
  {
    id: $id
    status: (if $passed { "pass" } else { "fail" })
    durationMs: $duration_ms
    checks: $eval.checks
    failure: (if $passed { null } else { $eval.failures | str join "; " })
  }
}
