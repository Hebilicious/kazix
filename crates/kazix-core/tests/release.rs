use std::collections::HashMap;
use std::path::PathBuf;

use cucumber::{StatsWriter, World, gherkin::Step, given, then, when};
use indexmap::IndexMap;
use kazix_core::blocks::{ReleaseBlock, newest_first};
use kazix_core::check::{BranchCheckOutcome, BranchView, ChangeStatus, ChangedFile, check_branch};
use kazix_core::config::{CONFIG_PKL_PATH, Config, ReleaseLanguage, VersionFile, parse_config};
use kazix_core::media_size::{MediaSize, media_size_of};
use kazix_core::notes::note_path_of;
use kazix_core::release::{
    github_body_of, parse_release, release_path_of, translation_file_name_of,
};
use kazix_core::versions::{read_version, write_version};

const FIXTURE_CONFIG: &str = r#"{
  "base": "origin/main",
  "notes": ".kazix/notes",
  "releases": ".kazix/releases",
  "packages": {
    "solver": {
      "paths": ["solver/src/**", "solver/Cargo.toml"],
      "version": {
        "bump": "branch",
        "files": [{ "format": "toml", "path": "solver/Cargo.toml", "table": "package", "key": "version" }]
      }
    },
    "worker": { "paths": ["workers/**"] },
    "app": {
      "paths": ["**"],
      "version": {
        "bump": "release",
        "files": [{ "format": "json", "path": "package.json", "key": "version" }]
      }
    }
  },
  "derived": ["build/inputs.yml", "build/traced/"],
  "release": { "package": "app", "tag": "v{version}", "areas": ["Map", "Route solver"] }
}"#;

#[derive(Debug, World)]
#[world(init = Self::new)]
struct KazixWorld {
    config: Config,
    changed: Vec<ChangedFile>,
    base: HashMap<String, String>,
    head: HashMap<String, String>,
    problems: Option<Vec<String>>,
    github: Option<String>,
    version_file: Option<(VersionFile, String)>,
    released_versions: Vec<String>,
}

impl KazixWorld {
    fn new() -> Self {
        Self {
            config: parse_config(FIXTURE_CONFIG).expect("valid fixture config"),
            changed: Vec::new(),
            base: HashMap::new(),
            head: HashMap::new(),
            problems: None,
            github: None,
            version_file: None,
            released_versions: Vec::new(),
        }
    }

    fn change(&mut self, status: ChangeStatus, path: String, content: Option<String>) {
        self.changed.push(ChangedFile {
            status,
            path: path.clone(),
        });
        match content {
            None => {
                self.head.remove(&path);
            }
            Some(c) => {
                self.head.insert(path, c);
            }
        }
    }
}

fn cargo_at(version: &str) -> String {
    format!("[package]\nname = \"solver\"\nversion = \"{version}\"\n")
}

fn package_json_at(version: &str) -> String {
    format!("{{\n  \"name\": \"app\",\n  \"version\": \"{version}\"\n}}\n")
}

fn changes_of(moves: &str) -> IndexMap<String, String> {
    moves
        .split(',')
        .map(|part| {
            let mut ws = part.split_whitespace();
            let pkg = ws.next().unwrap_or("").to_owned();
            let lvl = ws.next().unwrap_or("").to_owned();
            (pkg, lvl)
        })
        .collect()
}

fn note_text(kind: &str, moves: &str, summary: &str) -> String {
    serde_json::json!({
        "summary": summary,
        "kind": kind,
        "changes": changes_of(moves),
    })
    .to_string()
}

const PENDING_SUMMARY: &str =
    "A solved route is published from its result page as a link anyone can open.";

fn docstring_text(step: &Step) -> String {
    let raw = step.docstring.as_deref().unwrap_or("");
    let trimmed = raw.strip_prefix('\n').unwrap_or(raw);
    trimmed.strip_suffix('\n').unwrap_or(trimmed).to_owned()
}

#[given(expr = "a repository whose solver is at {string} and whose app is at {string}")]
fn repo_at_versions(world: &mut KazixWorld, solver: String, app: String) {
    for side in [&mut world.base, &mut world.head] {
        side.insert(CONFIG_PKL_PATH.to_owned(), FIXTURE_CONFIG.to_owned());
        side.insert("solver/Cargo.toml".to_owned(), cargo_at(&solver));
        side.insert("package.json".to_owned(), package_json_at(&app));
    }
}

#[given(expr = "the branch changes {string}")]
fn branch_changes(world: &mut KazixWorld, path: String) {
    world.base.insert(path.clone(), "before\n".to_owned());
    world.change(ChangeStatus::Modified, path, Some("after\n".to_owned()));
}

#[given(expr = "the branch adds the {string} note {string} moving {string}")]
fn branch_adds_note_moving(world: &mut KazixWorld, kind: String, name: String, moves: String) {
    let path = note_path_of(&world.config, &name);
    let text = note_text(&kind, &moves, "Routes are shared as links.");
    world.change(ChangeStatus::Added, path, Some(text));
}

#[given(expr = "the branch adds the {string} note {string} moving {string} and dropping {string}")]
fn branch_adds_note_dropping(
    world: &mut KazixWorld,
    kind: String,
    name: String,
    moves: String,
    dropped: String,
) {
    let path = note_path_of(&world.config, &name);
    let text = serde_json::json!({
        "summary": "Routes are faster.",
        "kind": kind,
        "changes": changes_of(&moves),
        "drops": [dropped],
    })
    .to_string();
    world.change(ChangeStatus::Added, path, Some(text));
}

#[given(expr = "the branch adds the note {string}:")]
fn branch_adds_raw_note(world: &mut KazixWorld, step: &Step, name: String) {
    let text = docstring_text(step);
    let path = note_path_of(&world.config, &name);
    world.change(ChangeStatus::Added, path, Some(text));
}

#[given(expr = "the pending note {string} moves {string}")]
fn pending_note_moves(world: &mut KazixWorld, name: String, moves: String) {
    let path = note_path_of(&world.config, &name);
    let text = note_text("feature", &moves, PENDING_SUMMARY);
    world.base.insert(path.clone(), text.clone());
    world.head.insert(path, text);
}

#[given(expr = "the branch removes the pending note {string}")]
fn branch_removes_pending_note(world: &mut KazixWorld, name: String) {
    let path = note_path_of(&world.config, &name);
    world
        .base
        .entry(path.clone())
        .or_insert_with(|| note_text("fix", "app patch", "Routes are shared as links."));
    world.change(ChangeStatus::Deleted, path, None);
}

#[given("the branch adds a dependency to the solver's manifest")]
fn branch_adds_solver_dep(world: &mut KazixWorld) {
    let manifest = world
        .head
        .get("solver/Cargo.toml")
        .cloned()
        .unwrap_or_default();
    world.change(
        ChangeStatus::Modified,
        "solver/Cargo.toml".to_owned(),
        Some(format!("{manifest}\n[dependencies]\nserde = \"1\"\n")),
    );
}

#[given(expr = "the branch raises the solver to {string}")]
fn branch_raises_solver(world: &mut KazixWorld, version: String) {
    world.change(
        ChangeStatus::Modified,
        "solver/Cargo.toml".to_owned(),
        Some(cargo_at(&version)),
    );
}

#[given(expr = "the branch raises the app to {string}")]
fn branch_raises_app(world: &mut KazixWorld, version: String) {
    world.change(
        ChangeStatus::Modified,
        "package.json".to_owned(),
        Some(package_json_at(&version)),
    );
}

#[given(expr = "the branch adds the release {string}:")]
fn branch_adds_release(world: &mut KazixWorld, step: &Step, version: String) {
    let text = docstring_text(step);
    let path = release_path_of(&world.config, &version);
    world.change(ChangeStatus::Added, path, Some(text));
}

#[given(expr = "the release {string} was published reading:")]
fn release_published_reading(world: &mut KazixWorld, step: &Step, version: String) {
    let text = docstring_text(step);
    let path = release_path_of(&world.config, &version);
    world.base.insert(path.clone(), text.clone());
    world.head.insert(path, text);
}

#[given(expr = "the published release {string} carries the screenshot {string}")]
fn published_release_carries_screenshot(world: &mut KazixWorld, version: String, file: String) {
    let path = release_path_of(&world.config, &version).replace("release.md", &file);
    world.base.insert(path.clone(), "png".to_owned());
    world.head.insert(path, "png".to_owned());
}

#[given(expr = "the branch replaces the screenshot {string} of the release {string}")]
fn branch_replaces_screenshot(world: &mut KazixWorld, file: String, version: String) {
    let path = release_path_of(&world.config, &version).replace("release.md", &file);
    world.change(ChangeStatus::Modified, path, Some("sharper png".to_owned()));
}

#[given(expr = "the branch changes the release {string} to read:")]
fn branch_changes_release(world: &mut KazixWorld, step: &Step, version: String) {
    let text = docstring_text(step);
    let path = release_path_of(&world.config, &version);
    world.change(ChangeStatus::Modified, path, Some(text));
}

#[given(expr = "the branch removes the release {string}")]
fn branch_removes_release(world: &mut KazixWorld, version: String) {
    let path = release_path_of(&world.config, &version);
    world.change(ChangeStatus::Deleted, path, None);
}

#[given(expr = "the release {string} has the screenshot {string}")]
fn release_has_screenshot(world: &mut KazixWorld, version: String, file: String) {
    let path = release_path_of(&world.config, &version).replace("release.md", &file);
    world.change(ChangeStatus::Added, path, Some("png".to_owned()));
}

#[given(expr = "the repository writes its releases in {string} too, from {string}")]
fn repo_writes_language(world: &mut KazixWorld, tag: String, since: String) {
    world.config.release.languages = vec![ReleaseLanguage { tag, since }];
}

#[given(expr = "the branch adds the {string} version of the release {string}:")]
fn branch_adds_translation(world: &mut KazixWorld, step: &Step, tag: String, version: String) {
    let text = docstring_text(step);
    let path = release_path_of(&world.config, &version)
        .replace("release.md", &translation_file_name_of(&tag));
    world.change(ChangeStatus::Added, path, Some(text));
}

#[given(expr = "the {string} version of the release {string} was published reading:")]
fn translation_published_reading(
    world: &mut KazixWorld,
    step: &Step,
    tag: String,
    version: String,
) {
    let text = docstring_text(step);
    let path = release_path_of(&world.config, &version)
        .replace("release.md", &translation_file_name_of(&tag));
    world.base.insert(path.clone(), text.clone());
    world.head.insert(path, text);
}

#[when("the branch is checked")]
fn when_branch_is_checked(world: &mut KazixWorld) {
    let notes_at_base: Vec<String> = world
        .base
        .keys()
        .filter(|k| k.starts_with(".kazix/notes/"))
        .cloned()
        .collect();
    let outcome = {
        let view = BranchView {
            config: &world.config,
            base_config: None,
            changed: world.changed.clone(),
            at_base: Box::new(|p| world.base.get(p).cloned()),
            at_head: Box::new(|p| world.head.get(p).cloned()),
            notes_at_base,
            files_at_head: Box::new(|dir| {
                world
                    .head
                    .keys()
                    .filter_map(|p| p.strip_prefix(dir).map(str::to_owned))
                    .collect()
            }),
            branch_name: None,
            author: None,
            strict: false,
        };
        check_branch(&view)
    };
    world.problems = Some(match outcome {
        BranchCheckOutcome::Accepted | BranchCheckOutcome::Skipped { .. } => Vec::new(),
        BranchCheckOutcome::Refused { problems } => problems,
    });
}

#[then("the branch is accepted")]
fn then_branch_accepted(world: &mut KazixWorld) {
    let problems = world.problems.as_ref().expect("branch was checked");
    assert!(
        problems.is_empty(),
        "expected no problems, got: {problems:?}"
    );
}

#[then(expr = "the check refuses it, naming {string}")]
fn then_check_refuses_naming(world: &mut KazixWorld, subject: String) {
    let problems = world.problems.as_ref().expect("branch was checked");
    assert!(
        problems.iter().any(|p| p.contains(&subject)),
        "expected a problem naming {subject:?}, got {problems:?}"
    );
}

#[then(expr = "the release {string} reads as blocks:")]
fn then_release_reads_as_blocks(world: &mut KazixWorld, step: &Step, version: String) {
    let json = docstring_text(step);
    let path = release_path_of(&world.config, &version);
    let parsed = parse_release(
        &world.config,
        &path,
        world.head.get(&path).map(String::as_str).unwrap_or(""),
    )
    .expect("release parses");
    let expected: Vec<ReleaseBlock> = serde_json::from_str(&json).expect("valid expected blocks");
    assert_eq!(parsed.blocks, expected);
}

#[given(expr = "releases {string} were written on {string}")]
fn given_releases_written(world: &mut KazixWorld, versions: String, date: String) {
    world.released_versions = versions
        .split(',')
        .map(|v| {
            let trimmed = v.trim();
            let path = release_path_of(&world.config, trimmed);
            let text = format!(
                "---\nversion: {trimmed}\ndate: {date}\ntitle: Release {trimmed}\nnotes: []\n---\n\nRelease {trimmed}.\n"
            );
            parse_release(&world.config, &path, &text)
                .expect("release parses")
                .version
        })
        .collect();
}

#[then(expr = "the application lists them as {string}")]
fn then_application_lists_order(world: &mut KazixWorld, order: String) {
    let expected: Vec<String> = order.split(',').map(|v| v.trim().to_owned()).collect();
    assert_eq!(newest_first(&world.released_versions), expected);
}

#[then(expr = "the file {string} reads as {int} by {int}")]
fn then_media_reads_as(_world: &mut KazixWorld, file: String, width: u32, height: u32) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/media")
        .join(&file);
    let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    assert_eq!(
        media_size_of(&file, &bytes),
        Some(MediaSize { width, height })
    );
}

#[when(expr = "the release {string} goes to GitHub")]
fn when_release_goes_to_github(world: &mut KazixWorld, version: String) {
    let path = release_path_of(&world.config, &version);
    let parsed = parse_release(
        &world.config,
        &path,
        world.head.get(&path).map(String::as_str).unwrap_or(""),
    )
    .expect("release parses");
    world.github = Some(github_body_of(&parsed, |file| {
        format!("https://example.test/releases/download/v{version}/{file}")
    }));
}

#[then("its GitHub body reads:")]
fn then_github_body_reads(world: &mut KazixWorld, step: &Step) {
    let expected = format!("{}\n", docstring_text(step));
    assert_eq!(world.github.as_deref(), Some(expected.as_str()));
}

#[given("a version file:")]
fn given_version_file(world: &mut KazixWorld, step: &Step) {
    let table = step.table.as_ref().expect("data table");
    let mut map = serde_json::Map::new();
    for row in &table.rows {
        let key = row.first().map(String::as_str).unwrap_or("");
        let val = row.get(1).map(String::as_str).unwrap_or("");
        map.insert(key.to_owned(), serde_json::Value::String(val.to_owned()));
    }
    let vf: VersionFile =
        serde_json::from_value(serde_json::Value::Object(map)).expect("valid VersionFile");
    world.version_file = Some((vf, String::new()));
}

#[given("it reads:")]
fn given_it_reads(world: &mut KazixWorld, step: &Step) {
    let text = docstring_text(step);
    let (_, ref mut content) = *world.version_file.as_mut().expect("version file given");
    *content = text;
}

#[then(expr = "it holds the version {string}")]
fn then_holds_version(world: &mut KazixWorld, version: String) {
    let (vf, content) = world.version_file.as_ref().expect("version file given");
    assert_eq!(read_version(vf, content).unwrap(), version);
}

#[when(expr = "kazix writes the version {string}")]
fn when_writes_version(world: &mut KazixWorld, version: String) {
    let (vf, content) = world.version_file.as_mut().expect("version file given");
    *content = write_version(vf, content, &version).expect("write version");
}

#[then("the file reads:")]
fn then_file_reads(world: &mut KazixWorld, step: &Step) {
    let expected = docstring_text(step);
    let (_, content) = world.version_file.as_ref().expect("version file given");
    assert_eq!(content, &expected);
}

async fn run_feature(rel_path: &str) {
    let feature = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel_path);
    let summary = KazixWorld::cucumber()
        .with_default_cli()
        .fail_on_skipped()
        .run(feature)
        .await;
    assert!(!summary.execution_has_failed(), "{rel_path} failed");
    assert_eq!(summary.skipped_steps(), 0, "{rel_path} had skipped steps");
    assert!(summary.passed_steps() > 0, "{rel_path} ran no steps");
}

#[tokio::test]
async fn release_gherkin_versions_parity() {
    run_feature("tests/features/kazix-versions.feature").await;
}

#[tokio::test]
async fn release_gherkin_check_parity() {
    run_feature("tests/features/kazix-check.feature").await;
}

#[tokio::test]
async fn release_gherkin_release_parity() {
    run_feature("tests/features/kazix-release.feature").await;
}
