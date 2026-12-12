//! Gherkin CLI parity test suite exercising the compiled `kazix` binary against real git repos and a `gh` shim.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use cucumber::{World, given, then, when};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use tempfile::TempDir;

const DEPLOYED_BUILD: &str = "dist/client";

fn default_config_pkl(languages: &[(&str, &str)]) -> String {
    let lang_entries = if languages.is_empty() {
        String::new()
    } else {
        let items: Vec<String> = languages
            .iter()
            .map(|(tag, since)| {
                format!(
                    "    new ReleaseLanguage {{\n      tag = \"{tag}\"\n      since = \"{since}\"\n    }}"
                )
            })
            .collect();
        format!("\n  languages {{\n{}\n  }}", items.join("\n"))
    };
    format!(
        r#"amends "package://pkg.pkl-lang.org/github.com/Hebilicious/kazix/kazix@0.1.1#/Kazix.pkl"

base = "main"
notes = ".kazix/notes"
releases = ".kazix/releases"

packages {{
  ["app"] {{
    paths {{ "src/**" }}
    version {{
      bump = "release"
      files {{
        new JsonVersionFile {{
          path = "package.json"
          key = "version"
        }}
      }}
    }}
  }}
  ["solver"] {{
    paths {{ "solver/**" }}
    version {{
      bump = "branch"
      files {{
        new TomlVersionFile {{
          path = "solver/Cargo.toml"
          table = "package"
          key = "version"
        }}
      }}
    }}
  }}
  ["tooling"] = module.toolingPackage(new Listing {{ "tools/**" }})
}}

release {{
  `package` = "app"
  modules = "src/releases"
  areas {{
    "Share a route"
  }}{lang_entries}
}}
"#
    )
}

fn unfilled_note_json() -> String {
    serde_json::to_string_pretty(&serde_json::json!({
        "summary": "A change worth noting",
        "kind": "feature",
        "changes": {}
    }))
    .unwrap()
}

fn changes_of(moves: &str) -> IndexMap<String, String> {
    let mut map = IndexMap::new();
    for part in moves.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let mut words = part.split_whitespace();
        let pkg = words.next().expect("package name");
        let level = words.next().expect("bump level");
        map.insert(pkg.to_owned(), level.to_owned());
    }
    map
}

fn large_details(kilobytes: usize) -> String {
    let target = kilobytes * 1024;
    let line = "Detail line describing a large release change cleanly for verification.\n";
    let mut out = String::with_capacity(target + line.len());
    while out.len() < target {
        out.push_str(line);
    }
    out.truncate(target);
    out
}

#[derive(Debug, Default, World)]
struct CliWorld {
    dir: Option<TempDir>,
    gh_bin: Option<PathBuf>,
    gh_mock: Option<PathBuf>,
    exit: Option<i32>,
    stdout: String,
    output: String,
}

impl CliWorld {
    fn root(&self) -> &Path {
        self.dir.as_ref().expect("world initialized").path()
    }

    fn gh_mock(&self) -> &Path {
        self.gh_mock.as_ref().expect("gh mock initialized")
    }

    fn write(&self, rel: &str, content: &str) {
        let path = self.root().join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, content).unwrap();
    }

    fn read(&self, rel: &str) -> String {
        fs::read_to_string(self.root().join(rel)).unwrap()
    }

    fn git(&self, args: &[&str]) -> String {
        let out = Command::new("git")
            .args(args)
            .current_dir(self.root())
            .env("GIT_AUTHOR_NAME", "Kazix Test")
            .env("GIT_AUTHOR_EMAIL", "test@kazix.example")
            .env("GIT_COMMITTER_NAME", "Kazix Test")
            .env("GIT_COMMITTER_EMAIL", "test@kazix.example")
            .output()
            .expect("git execution");
        assert!(
            out.status.success(),
            "git {} failed:\n{}\n{}",
            args.join(" "),
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }

    fn commit_all(&self, message: &str) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-m", message]);
    }

    fn write_pending_note(&self, branch: &str, note: &str, moves: &str, details: Option<&str>) {
        self.git(&["switch", "--quiet", branch]);
        let mut doc = serde_json::json!({
            "summary": "A change worth noting",
            "kind": "feature",
            "changes": changes_of(moves)
        });
        if let Some(d) = details {
            doc["details"] = serde_json::json!(d);
        }
        self.write(
            &format!(".kazix/notes/{note}.json"),
            &serde_json::to_string_pretty(&doc).unwrap(),
        );
        self.commit_all(&format!("Note {note}"));
    }

    fn run_kazix(&mut self, args: &[&str]) {
        let path_env = std::env::var("PATH").unwrap_or_default();
        let gh_bin = self.gh_bin.as_ref().expect("gh bin").display().to_string();
        let combined_path = format!("{gh_bin}:{path_env}");
        let out = Command::new(env!("CARGO_BIN_EXE_kazix"))
            .args(args)
            .current_dir(self.root())
            .env("PATH", combined_path)
            .env("GH_MOCK_DIR", self.gh_mock())
            .env_remove("GITHUB_OUTPUT")
            .output()
            .expect("failed to execute kazix binary");
        self.exit = Some(out.status.code().unwrap_or(-1));
        self.stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&out.stderr);
        self.output = format!("{}{}", self.stdout, stderr);
    }

    fn gh_calls(&self) -> Vec<GhCallRecord> {
        let log_path = self.gh_mock().join("calls.jsonl");
        let Ok(text) = fs::read_to_string(log_path) else {
            return Vec::new();
        };
        text.lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    fn held_release(&self, tag: &str) -> GhReleaseRecord {
        let path = self.gh_mock().join("releases").join(format!("{tag}.json"));
        let text = fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("missing mock release {tag} at {}: {e}", path.display()));
        serde_json::from_str(&text).unwrap()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct GhCallRecord {
    args: Vec<String>,
    body: String,
    changed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct GhAssetRecord {
    name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct GhReleaseRecord {
    name: String,
    body: String,
    #[serde(default)]
    assets: Vec<GhAssetRecord>,
}

#[given(
    expr = "a repository whose solver is at {string} and whose app is at {string}, committed on {string}"
)]
fn given_repo(world: &mut CliWorld, solver_ver: String, app_ver: String, branch: String) {
    let dir = TempDir::new().unwrap();
    let mock_dir = TempDir::new().unwrap();
    let gh_bin = mock_dir.path().join("bin");
    let gh_mock = mock_dir.path().join("mock");
    fs::create_dir_all(&gh_bin).unwrap();
    fs::create_dir_all(gh_mock.join("releases")).unwrap();

    let exe = std::env::current_exe().unwrap();
    let shim = gh_bin.join("gh");
    let script = format!(
        "#!/bin/sh\nexec env KAZIX_FAKE_GH_MODE=1 GH_MOCK_DIR=\"{}\" \"{}\" \"$@\"\n",
        gh_mock.display(),
        exe.display()
    );
    fs::write(&shim, script).unwrap();
    fs::set_permissions(&shim, fs::Permissions::from_mode(0o755)).unwrap();
    let _ = mock_dir.keep();

    world.dir = Some(dir);
    world.gh_bin = Some(gh_bin);
    world.gh_mock = Some(gh_mock);

    world.git(&["init", "--quiet", "--initial-branch", &branch]);
    world.git(&[
        "remote",
        "add",
        "origin",
        "https://github.com/owner/repo.git",
    ]);
    world.write("kazix.pkl", &default_config_pkl(&[]));
    world.write(
        "package.json",
        &format!(
            "{{\n  \"name\": \"app\",\n  \"version\": \"{app_ver}\",\n  \"type\": \"module\"\n}}\n"
        ),
    );
    world.write(
        "solver/Cargo.toml",
        &format!("[package]\nname = \"solver\"\nversion = \"{solver_ver}\"\n"),
    );
    world.write(".gitignore", &format!("{DEPLOYED_BUILD}/\n"));
    world.commit_all("Initial state");
}

#[given(expr = "the branch {string} changes {string} with the note {string} moving {string}")]
fn branch_changes_with_note(
    world: &mut CliWorld,
    branch: String,
    file: String,
    note: String,
    moves: String,
) {
    world.git(&["switch", "--quiet", "--create", &branch]);
    world.write(&file, &format!("// changed on {branch}\n"));
    let doc = serde_json::json!({
        "summary": "A change worth noting",
        "kind": "feature",
        "changes": changes_of(&moves)
    });
    world.write(
        &format!(".kazix/notes/{note}.json"),
        &serde_json::to_string_pretty(&doc).unwrap(),
    );
    world.commit_all(&format!("Change {file}"));
}

#[given(expr = "the branch {string} changes {string} with the unfilled note {string}")]
fn branch_changes_unfilled(world: &mut CliWorld, branch: String, file: String, note: String) {
    world.git(&["switch", "--quiet", "--create", &branch]);
    world.write(&file, &format!("// changed on {branch}\n"));
    world.write(&format!(".kazix/notes/{note}.json"), &unfilled_note_json());
    world.commit_all(&format!("Change {file}"));
}

#[given(expr = "the branch {string} adds {string} and the unfilled note {string}, all uncommitted")]
fn branch_adds_uncommitted(world: &mut CliWorld, branch: String, file: String, note: String) {
    world.git(&["switch", "--quiet", "--create", &branch]);
    world.write(&file, &format!("// changed on {branch}\n"));
    world.write(&format!(".kazix/notes/{note}.json"), &unfilled_note_json());
}

#[given(expr = "the branch {string} adds only the unfilled note {string}")]
fn branch_adds_only_unfilled(world: &mut CliWorld, branch: String, note: String) {
    world.git(&["switch", "--quiet", "--create", &branch]);
    world.write(&format!(".kazix/notes/{note}.json"), &unfilled_note_json());
    world.commit_all(&format!("Note {note}"));
}

#[given(expr = "the branch {string} changes {string} without a note")]
fn branch_changes_without_note(world: &mut CliWorld, branch: String, file: String) {
    world.git(&["switch", "--quiet", "--create", &branch]);
    world.write(&file, &format!("// changed on {branch}\n"));
    world.commit_all(&format!("Change {file}"));
}

#[given(expr = "{string} then changes {string} without a note")]
fn then_changes_without_note(world: &mut CliWorld, branch: String, file: String) {
    world.git(&["switch", "--quiet", &branch]);
    world.write(&file, "// changed upstream\n");
    world.commit_all(&format!("Change {file}"));
}

#[given(expr = "{string} holds the pending note {string} moving {string}")]
fn holds_pending_note(world: &mut CliWorld, branch: String, note: String, moves: String) {
    world.write_pending_note(&branch, &note, &moves, None);
}

#[given(expr = "{string} holds the pending note {string} with {int} KiB of details")]
fn holds_large_pending_note(world: &mut CliWorld, branch: String, note: String, kb: usize) {
    let details = large_details(kb);
    world.write_pending_note(&branch, &note, "app minor", Some(&details));
}

#[given(
    expr = "the release {string} is written for the note {string} with the screenshot {string}"
)]
fn release_written(world: &mut CliWorld, version: String, note: String, screenshot: String) {
    let content = [
        "---".to_owned(),
        format!("version: {version}"),
        "date: 2026-10-08".to_owned(),
        format!("title: Release {version}"),
        format!("notes: [{note}]"),
        "---".to_owned(),
        String::new(),
        "A route you solved can now be opened by anyone.".to_owned(),
        String::new(),
        "## Share a route".to_owned(),
        String::new(),
        "Publish it from the result page.".to_owned(),
        String::new(),
        format!("![The shared route page](./{screenshot})"),
        String::new(),
    ]
    .join("\n");
    world.write(&format!(".kazix/releases/{version}/release.md"), &content);
    world.write(&format!(".kazix/releases/{version}/{screenshot}"), "png");
}

#[given(expr = "the screenshot {string} is the fixture {string}")]
fn screenshot_is_fixture(world: &mut CliWorld, file: String, fixture: String) {
    let fixture_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../kazix-core/tests/fixtures/media")
        .join(fixture);
    let bytes = fs::read(fixture_path).unwrap();
    let releases = world.root().join(".kazix/releases");
    for entry in fs::read_dir(releases).unwrap().flatten() {
        let p = entry.path().join(&file);
        if p.exists() {
            fs::write(p, &bytes).unwrap();
        }
    }
}

#[given(expr = "{string} writes its releases in {string} too, from {string}")]
fn writes_in_language(world: &mut CliWorld, branch: String, tag: String, since: String) {
    world.git(&["switch", "--quiet", &branch]);
    let cfg = default_config_pkl(&[(&tag, &since)]);
    world.write("kazix.pkl", &cfg);
    world.commit_all(&format!("Write releases in {tag}"));
}

#[given(
    expr = "the {string} version of the release {string} is titled {string}, recording the source kazix release-source prints"
)]
fn translation_written(world: &mut CliWorld, tag: String, version: String, title: String) {
    let english = world.read(&format!(".kazix/releases/{version}/release.md"));
    let second_fence = english[3..].find("---").unwrap() + 6;
    let body = &english[second_fence..];
    world.run_kazix(&["release-source", "show", "--release", &version]);
    assert_eq!(world.exit, Some(0), "{}", world.output);
    let parsed: BTreeMap<String, serde_json::Value> = serde_json::from_str(&world.stdout).unwrap();
    let source = parsed["source"].as_str().unwrap();
    world.write(
        &format!(".kazix/releases/{version}/release.{tag}.md"),
        &format!("---\nversion: {version}\ntitle: {title}\nsource: {source}\n---\n{body}"),
    );
}

#[given(expr = "the screenshot {string} weighs {int} MB")]
fn screenshot_weighs_mb(world: &mut CliWorld, screenshot: String, megabytes: usize) {
    let releases = world.root().join(".kazix/releases");
    for entry in fs::read_dir(releases).unwrap().flatten() {
        let p = entry.path().join(&screenshot);
        if p.exists() {
            fs::write(p, vec![1u8; megabytes * 1_000_000]).unwrap();
        }
    }
}

#[given(expr = "kazix accepts the release")]
#[when(expr = "kazix accepts the release")]
fn accepts_release(world: &mut CliWorld) {
    world.run_kazix(&["release", "accept"]);
    assert_eq!(world.exit, Some(0), "{}", world.output);
}

#[given(expr = "the release is committed on {string}")]
fn release_committed(world: &mut CliWorld, branch: String) {
    world.git(&["switch", "--quiet", &branch]);
    world.commit_all("Release");
}

#[given(expr = "the deployed build holds the modules of {string}")]
fn deployed_build_holds(world: &mut CliWorld, versions: String) {
    let dir = world.root().join(DEPLOYED_BUILD);
    fs::create_dir_all(&dir).unwrap();
    for ver in versions.split(',').map(str::trim) {
        fs::write(
            dir.join(format!("{ver}.generated-Hash0123.js")),
            "export default {};\n",
        )
        .unwrap();
    }
}

#[given(expr = "GitHub already has the release {string}")]
fn github_already_has(world: &mut CliWorld, tag: String) {
    let path = world.gh_mock().join("releases").join(format!("{tag}.json"));
    let rec = GhReleaseRecord::default();
    fs::write(path, serde_json::to_string(&rec).unwrap()).unwrap();
}

#[given(expr = "kazix creates the GitHub releases of {string}")]
#[when(expr = "kazix creates the GitHub releases of {string}")]
fn creates_github_releases(world: &mut CliWorld, branch: String) {
    world.run_kazix(&[
        "github-release",
        "--commit",
        &branch,
        "--build",
        DEPLOYED_BUILD,
    ]);
    assert_eq!(world.exit, Some(0), "{}", world.output);
}

#[given(expr = "{string} corrects the release {string} to say {string}")]
fn corrects_release_text(world: &mut CliWorld, branch: String, version: String, sentence: String) {
    world.git(&["switch", "--quiet", &branch]);
    let rel = format!(".kazix/releases/{version}/release.md");
    let written = world.read(&rel);
    assert!(
        written.contains("Publish it from the result page."),
        "{written}"
    );
    world.write(
        &rel,
        &written.replace("Publish it from the result page.", &sentence),
    );
    world.commit_all(&format!("Correct the words of release {version}"));
}

#[given(expr = "{string} corrects the release {string}, showing {string} in place of {string}")]
fn corrects_release_screenshot(
    world: &mut CliWorld,
    branch: String,
    version: String,
    shown: String,
    replaced: String,
) {
    world.git(&["switch", "--quiet", &branch]);
    let rel = format!(".kazix/releases/{version}/release.md");
    let written = world.read(&rel);
    assert!(written.contains(&format!("./{replaced}")), "{written}");
    world.write(
        &rel,
        &written.replace(&format!("./{replaced}"), &format!("./{shown}")),
    );
    fs::remove_file(
        world
            .root()
            .join(format!(".kazix/releases/{version}/{replaced}")),
    )
    .unwrap();
    world.write(
        &format!(".kazix/releases/{version}/{shown}"),
        "a sharper png",
    );
    world.commit_all(&format!("Correct the screenshot of release {version}"));
}

#[given(expr = "production is then deployed from a build without release modules")]
fn production_without_modules(world: &mut CliWorld) {
    let dir = world.root().join(DEPLOYED_BUILD);
    if dir.exists() {
        fs::remove_dir_all(&dir).unwrap();
    }
    fs::create_dir_all(&dir).unwrap();
}

#[given(expr = "{string} holds a release {string} kazix cannot read")]
fn holds_unreadable_release(world: &mut CliWorld, branch: String, version: String) {
    world.git(&["switch", "--quiet", &branch]);
    world.write(
        &format!(".kazix/releases/{version}/release.md"),
        "no front matter\n",
    );
    world.commit_all(&format!("Break release {version}"));
}

#[given(expr = "the application's module for the release {string} cannot be written")]
fn app_module_unwritable(world: &mut CliWorld, version: String) {
    fs::create_dir_all(
        world
            .root()
            .join(format!("src/releases/{version}.generated.ts")),
    )
    .unwrap();
}

#[when(expr = "kazix checks {string} against {string}")]
#[then(expr = "kazix checks {string} against {string}")]
fn checks_against(world: &mut CliWorld, head: String, base: String) {
    world.run_kazix(&["branch", "check", "--base", &base, "--head", &head]);
}

#[when(expr = "kazix raises the versions on {string} from {string}")]
#[then(expr = "kazix raises the versions on {string} from {string}")]
fn raises_versions(world: &mut CliWorld, branch: String, base: String) {
    world.git(&["switch", "--quiet", &branch]);
    world.run_kazix(&["versions", "write", "--base", &base]);
    assert_eq!(world.exit, Some(0), "{}", world.output);
    if !world.git(&["status", "--porcelain"]).is_empty() {
        world.commit_all("Raise the versions");
    }
}

#[when(expr = "kazix tries to raise the versions from {string}")]
fn tries_raise_versions(world: &mut CliWorld, base: String) {
    world.run_kazix(&["versions", "write", "--base", &base]);
}

#[when(expr = "kazix drops {string} on {string}")]
fn drops_note(world: &mut CliWorld, note: String, branch: String) {
    world.git(&["switch", "--quiet", &branch]);
    world.run_kazix(&["notes", "drop", "--note", &note]);
    assert_eq!(world.exit, Some(0), "{}", world.output);
    world.commit_all(&format!("Drop {note}"));
}

#[when(expr = "kazix refuses the release")]
fn refuses_release(world: &mut CliWorld) {
    world.run_kazix(&["release", "accept"]);
}

#[when(expr = "kazix tries to create the GitHub releases of {string}")]
fn tries_github_releases(world: &mut CliWorld, branch: String) {
    fs::create_dir_all(world.root().join(DEPLOYED_BUILD)).unwrap();
    world.run_kazix(&[
        "github-release",
        "--commit",
        &branch,
        "--build",
        DEPLOYED_BUILD,
    ]);
}

#[when(expr = "kazix lists the pending notes")]
fn lists_pending_notes(world: &mut CliWorld) {
    world.run_kazix(&["notes", "pending"]);
}

#[then(expr = "kazix accepts it")]
fn accepted(world: &mut CliWorld) {
    assert_eq!(world.exit, Some(0), "{}", world.output);
}

#[then(expr = "kazix exits 1, naming {string}")]
fn exits_1_naming(world: &mut CliWorld, subject: String) {
    assert_eq!(world.exit, Some(1), "{}", world.output);
    assert!(
        world.output.contains(&subject),
        "expected refusal naming {:?}: {}",
        subject,
        world.output
    );
}

#[then(expr = "the solver's manifest holds {string}")]
fn solver_manifest_holds(world: &mut CliWorld, version: String) {
    let text = world.read("solver/Cargo.toml");
    assert!(text.contains(&format!("version = \"{version}\"")), "{text}");
}

#[then(expr = "the app's manifest holds {string}")]
fn app_manifest_holds(world: &mut CliWorld, version: String) {
    let text = world.read("package.json");
    assert_eq!(
        text,
        format!(
            "{{\n  \"name\": \"app\",\n  \"version\": \"{version}\",\n  \"type\": \"module\"\n}}\n"
        )
    );
}

#[then(expr = "the note {string} names {string}")]
fn note_names(world: &mut CliWorld, note: String, moves: String) {
    let text = world.read(&format!(".kazix/notes/{note}.json"));
    let parsed: serde_json::Value = serde_json::from_str(&text).unwrap();
    let expected: serde_json::Value = serde_json::to_value(changes_of(&moves)).unwrap();
    assert_eq!(parsed["changes"], expected);
}

#[then(expr = "kazix changes nothing when it raises the versions again from {string}")]
fn changes_nothing_raising_again(world: &mut CliWorld, base: String) {
    world.run_kazix(&["versions", "write", "--base", &base]);
    assert_eq!(world.exit, Some(0), "{}", world.output);
    assert_eq!(world.git(&["status", "--porcelain"]), "");
}

#[then(
    expr = "kazix reports that the note {string} names {string}, which the branch does not touch"
)]
fn reports_untouched(world: &mut CliWorld, note: String, name: String) {
    assert_eq!(world.exit, Some(0), "{}", world.output);
    let parsed: serde_json::Value = serde_json::from_str(&world.stdout).unwrap();
    assert_eq!(parsed["untouched"][&note], serde_json::json!([name]));
}

#[then(expr = "the note {string} is gone")]
fn note_is_gone(world: &mut CliWorld, note: String) {
    assert!(
        !world
            .root()
            .join(format!(".kazix/notes/{note}.json"))
            .exists()
    );
}

#[then(expr = "the note {string} is still pending")]
fn note_is_still_pending(world: &mut CliWorld, note: String) {
    assert!(
        world
            .root()
            .join(format!(".kazix/notes/{note}.json"))
            .exists()
    );
}

#[then(
    expr = "the application's module for the release {string} sizes its screenshot at {int} by {int}"
)]
fn module_sizes_screenshot(world: &mut CliWorld, version: String, width: u32, height: u32) {
    let text = world.read(&format!("src/releases/{version}.generated.ts"));
    assert!(text.contains(&format!("version: \"{version}\"")), "{text}");
    assert!(text.contains(&format!("width: {width}")), "{text}");
    assert!(text.contains(&format!("height: {height}")), "{text}");
}

#[then(expr = "the application's module for the release {string} in {string} is titled {string}")]
fn module_in_language_titled(world: &mut CliWorld, version: String, tag: String, title: String) {
    let text = world.read(&format!("src/releases/{version}.{tag}.generated.ts"));
    assert!(text.contains(&format!("version: \"{version}\"")), "{text}");
    assert!(text.contains(&format!("title: \"{title}\"")), "{text}");
}

#[then(expr = "GitHub creates the release {string} at the commit that added it, titled {string}")]
fn github_creates_at_added_commit(world: &mut CliWorld, tag: String, title: String) {
    let calls = world.gh_calls();
    let call = calls
        .iter()
        .find(|c| {
            c.args.first().map(String::as_str) == Some("release")
                && c.args.get(1).map(String::as_str) == Some("create")
                && c.args.contains(&tag)
        })
        .unwrap_or_else(|| panic!("GitHub was never asked to create {tag}: {calls:?}"));
    let release_file = format!(".kazix/releases/{}/release.md", &tag[1..]);
    let added = world.git(&[
        "log",
        "--diff-filter=A",
        "--format=%H",
        "-1",
        "--",
        &release_file,
    ]);
    let head = world.git(&["rev-parse", "HEAD"]);
    assert_ne!(added, head, "release must be tagged behind later commit");
    let flag = |name: &str| {
        call.args
            .iter()
            .position(|a| a == name)
            .and_then(|i| call.args.get(i + 1))
            .cloned()
    };
    assert_eq!(flag("--target").as_deref(), Some(added.as_str()));
    assert_eq!(flag("--title").as_deref(), Some(title.as_str()));
}

#[then(expr = "the release uploads {string} and links it from the body")]
fn release_uploads_and_links(world: &mut CliWorld, screenshot: String) {
    let calls = world.gh_calls();
    let call = calls
        .iter()
        .find(|c| {
            c.args.first().map(String::as_str) == Some("release")
                && c.args.get(1).map(String::as_str) == Some("create")
        })
        .expect("at least one gh release create call");
    assert!(
        call.args
            .iter()
            .any(|a| a.ends_with(&format!("/{screenshot}"))),
        "{:?}",
        call.args
    );
    assert!(
        call.body.contains(&format!(
            "https://github.com/owner/repo/releases/download/v0.2.0/{screenshot}"
        )),
        "{}",
        call.body
    );
}

#[then(expr = "GitHub creates the releases {string}")]
fn github_creates_releases(world: &mut CliWorld, tags: String) {
    let expected: Vec<String> = tags.split(',').map(|t| t.trim().to_owned()).collect();
    let actual: Vec<String> = world
        .gh_calls()
        .into_iter()
        .filter(|c| {
            c.args.first().is_some_and(|a| a == "release")
                && c.args.get(1).is_some_and(|a| a == "create")
        })
        .filter_map(|c| c.args.into_iter().find(|a| expected.contains(a)))
        .collect();
    assert_eq!(actual, expected);
}

#[then(expr = "GitHub's release {string} reads {string}")]
fn github_release_reads(world: &mut CliWorld, tag: String, text: String) {
    let rec = world.held_release(&tag);
    assert!(rec.body.contains(&text), "{}", rec.body);
}

#[then(expr = "GitHub's release {string} holds only {string}")]
fn github_release_holds_only(world: &mut CliWorld, tag: String, files: String) {
    let rec = world.held_release(&tag);
    let mut actual: Vec<String> = rec.assets.into_iter().map(|a| a.name).collect();
    actual.sort();
    let expected: Vec<String> = files.split(',').map(|f| f.trim().to_owned()).collect();
    assert_eq!(actual, expected);
}

#[then(expr = "kazix changes nothing on GitHub when it runs again on {string}")]
fn changes_nothing_on_github(world: &mut CliWorld, branch: String) {
    let before = world.gh_calls().into_iter().filter(|c| c.changed).count();
    world.run_kazix(&[
        "github-release",
        "--commit",
        &branch,
        "--build",
        DEPLOYED_BUILD,
    ]);
    assert_eq!(world.exit, Some(0), "{}", world.output);
    let after = world.gh_calls().into_iter().filter(|c| c.changed).count();
    assert_eq!(after, before);
}

#[then(expr = "kazix exits 0 with valid JSON holding the complete {int} KiB note {string}")]
fn exits_0_with_large_json(world: &mut CliWorld, kb: usize, note: String) {
    assert_eq!(world.exit, Some(0), "{}", world.output);
    let parsed: serde_json::Value = serde_json::from_str(&world.stdout).unwrap();
    let notes = parsed["notes"].as_array().unwrap();
    let found = notes
        .iter()
        .find(|n| n["name"] == note)
        .expect("note present");
    assert_eq!(found["details"].as_str(), Some(large_details(kb).as_str()));
}

#[tokio::main]
async fn main() {
    if std::env::var_os("KAZIX_FAKE_GH_MODE").is_some() {
        fake_gh_main();
        return;
    }

    CliWorld::cucumber()
        .fail_on_skipped()
        .with_default_cli()
        .run_and_exit("tests/features/kazix-cli.feature")
        .await;
}

fn fake_gh_main() {
    let mock_dir = PathBuf::from(std::env::var("GH_MOCK_DIR").expect("GH_MOCK_DIR"));
    let args: Vec<String> = std::env::args().skip(1).collect();
    let releases_dir = mock_dir.join("releases");
    fs::create_dir_all(&releases_dir).unwrap();

    let mut body = String::new();
    let mut changed = false;

    match args.as_slice() {
        [cmd, path, ..] if cmd == "api" && path.contains("/releases?") => println!("[]"),
        [cmd, sub, ..] if cmd == "release" && sub == "view" => {
            let tag = &args[2];
            let p = releases_dir.join(format!("{tag}.json"));
            if p.exists() {
                print!("{}", fs::read_to_string(p).unwrap());
            } else {
                eprintln!("release not found");
                std::process::exit(1);
            }
        }
        [cmd, sub, ..] if cmd == "release" && sub == "create" => {
            changed = true;
            let tag = &args[2];
            let title = flag_value(&args, "--title").unwrap_or_default();
            body = notes_value(&args);
            let assets = collect_asset_args(&args[3..]);
            let rec = GhReleaseRecord {
                name: title,
                body: body.clone(),
                assets,
            };
            fs::write(
                releases_dir.join(format!("{tag}.json")),
                serde_json::to_string(&rec).unwrap(),
            )
            .unwrap();
        }
        [cmd, sub, ..] if cmd == "release" && sub == "edit" => {
            changed = true;
            let tag = &args[2];
            let p = releases_dir.join(format!("{tag}.json"));
            let mut rec: GhReleaseRecord =
                serde_json::from_str(&fs::read_to_string(&p).unwrap()).unwrap();
            if let Some(title) = flag_value(&args, "--title") {
                rec.name = title;
            }
            let updated_body = notes_value(&args);
            if !updated_body.is_empty() {
                body = updated_body.clone();
                rec.body = updated_body;
            }
            fs::write(p, serde_json::to_string(&rec).unwrap()).unwrap();
        }
        [cmd, sub, ..] if cmd == "release" && sub == "upload" => {
            changed = true;
            let tag = &args[2];
            let p = releases_dir.join(format!("{tag}.json"));
            let mut rec: GhReleaseRecord =
                serde_json::from_str(&fs::read_to_string(&p).unwrap()).unwrap();
            for asset in collect_asset_args(&args[3..]) {
                if !rec.assets.iter().any(|a| a.name == asset.name) {
                    rec.assets.push(asset);
                }
            }
            fs::write(p, serde_json::to_string(&rec).unwrap()).unwrap();
        }
        [cmd, sub, ..] if cmd == "release" && sub == "delete-asset" => {
            changed = true;
            let tag = &args[2];
            let asset = &args[3];
            let p = releases_dir.join(format!("{tag}.json"));
            let mut rec: GhReleaseRecord =
                serde_json::from_str(&fs::read_to_string(&p).unwrap()).unwrap();
            rec.assets.retain(|a| &a.name != asset);
            fs::write(p, serde_json::to_string(&rec).unwrap()).unwrap();
        }
        [cmd, sub, ..] if cmd == "repo" && sub == "view" => {
            println!("owner/repo");
        }
        _ => {}
    }

    let log_entry = serde_json::to_string(&GhCallRecord {
        args,
        body,
        changed,
    })
    .unwrap();
    let log_path = mock_dir.join("calls.jsonl");
    let existing = fs::read_to_string(&log_path).unwrap_or_default();
    fs::write(log_path, format!("{existing}{log_entry}\n")).unwrap();
}

fn flag_value(args: &[String], flag: &str) -> Option<String> {
    args.iter()
        .position(|a| a == flag)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

fn notes_value(args: &[String]) -> String {
    if let Some(file) = flag_value(args, "--notes-file") {
        return fs::read_to_string(file).unwrap_or_default();
    }
    flag_value(args, "--notes").unwrap_or_default()
}

fn collect_asset_args(args: &[String]) -> Vec<GhAssetRecord> {
    let mut assets = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if a == "--target" || a == "--title" || a == "--notes-file" || a == "--notes" {
            i += 2;
            continue;
        }
        if a.starts_with("--") {
            i += 1;
            continue;
        }
        if let Some(name) = Path::new(a).file_name().and_then(|n| n.to_str()) {
            assets.push(GhAssetRecord {
                name: name.to_owned(),
            });
        }
        i += 1;
    }
    assets
}
