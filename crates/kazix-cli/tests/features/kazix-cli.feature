@node-test
Feature: kazix reads a real repository's history the way its rules assume
  The rules decide on what a branch changed, the versions its base held, and the
  commit that added a release. The command line reads those from git, so it is
  run here against a real repository: a base branch, a task branch, and a GitHub
  that only records what it is asked to publish.

  Background:
    Given a repository whose solver is at "0.1.0" and whose app is at "0.1.0", committed on "main"

  @scenario:kazix-cli-measures-from-the-fork @i0
  Scenario: A branch is measured from where it left its base, not from where the base moved since
    Given the branch "share" changes "src/route.ts" with the note "share-a-route" moving "app minor"
    And "main" then changes "solver/src/tuning.rs" without a note
    When kazix checks "share" against "main"
    Then kazix accepts it

  @scenario:kazix-cli-exits-1-on-a-refused-branch @i0
  Scenario: A refused branch makes kazix exit 1 with the reason, which $integrate stops on
    Given the branch "untold" changes "src/route.ts" without a note
    When kazix checks "untold" against "main"
    Then kazix exits 1, naming ".kazix/notes/"

  @scenario:kazix-cli-raises-the-solver-on-its-branch @i0
  Scenario: kazix version raises the solver to what the branch's note asks, and the branch is then accepted
    Given the branch "faster" changes "solver/src/search.rs" with the note "faster-search" moving "solver minor"
    When kazix raises the versions on "faster" from "main"
    Then the solver's manifest holds "0.2.0"
    And kazix checks "faster" against "main"
    And kazix accepts it

  @scenario:kazix-cli-version-adds-a-package-a-note-misses @i3
  Scenario: kazix version adds the package a note misses and keeps the level its author wrote
    Given the branch "lint-rule" changes "tools/lint.ts" with the note "lint-rule" moving "app minor"
    And "lint-rule" then changes "src/route.ts" without a note
    When kazix raises the versions on "lint-rule" from "main"
    Then the note "lint-rule" names "app minor, tooling patch"
    And kazix checks "lint-rule" against "main"
    And kazix accepts it

  @scenario:kazix-cli-version-fills-a-note-without-changes @i3
  Scenario: A note that names no package gets every package the branch touches at patch, and the solver follows
    Given the branch "faster" changes "solver/src/search.rs" with the unfilled note "faster-search"
    And "faster" then changes "tools/bench.ts" without a note
    When kazix raises the versions on "faster" from "main"
    Then the note "faster-search" names "solver patch, tooling patch"
    And the solver's manifest holds "0.1.1"
    And kazix checks "faster" against "main"
    And kazix accepts it
    And kazix changes nothing when it raises the versions again from "main"

  @scenario:kazix-cli-version-measures-from-the-branch-below @i3
  Scenario: In a stack, a note names only what its own layer touches
    Given the branch "lower" changes "tools/lint.ts" with the note "lower-layer" moving "tooling patch"
    And the branch "upper" changes "src/route.ts" with the unfilled note "upper-layer"
    When kazix raises the versions on "upper" from "lower"
    Then the note "upper-layer" names "app patch"
    And kazix checks "upper" against "lower"
    And kazix accepts it

  @scenario:kazix-cli-version-reads-uncommitted-work @i3
  Scenario: kazix version counts a change that is not committed yet
    Given the branch "tidy" adds "tools/new.ts" and the unfilled note "tidy-tools", all uncommitted
    When kazix raises the versions on "tidy" from "main"
    Then the note "tidy-tools" names "tooling patch"
    And kazix checks "tidy" against "main"
    And kazix accepts it

  @scenario:kazix-cli-version-reports-an-untouched-package @i3
  Scenario: kazix version keeps and reports an entry for a package the branch does not touch
    Given the branch "share" changes "src/route.ts" with the note "share-a-route" moving "app patch, tooling minor"
    When kazix raises the versions on "share" from "main"
    Then the note "share-a-route" names "app patch, tooling minor"
    And kazix reports that the note "share-a-route" names "tooling", which the branch does not touch

  @scenario:kazix-cli-version-refuses-a-note-with-nothing-to-name @i3
  Scenario: kazix version refuses a note it has no package to fill with
    Given the branch "empty" adds only the unfilled note "empty-note"
    When kazix tries to raise the versions from "main"
    Then kazix exits 1, naming "empty-note"

  @scenario:kazix-cli-refuses-an-unfilled-note @i0
  Scenario: A committed note that names no package is refused, naming the command that fills it
    Given the branch "untold" changes "src/route.ts" with the unfilled note "untold-note"
    When kazix checks "untold" against "main"
    Then kazix exits 1, naming "kazix version"

  @scenario:kazix-cli-drops-a-pending-note @i3
  Scenario: kazix drop removes a pending note and records it in a note kazix version has not filled yet, and the branch is then accepted
    Given "main" holds the pending note "share-a-route" moving "app minor"
    And the branch "unshare" changes "src/route.ts" with the unfilled note "unshare-routes"
    When kazix drops "share-a-route" on "unshare"
    Then the note "share-a-route" is gone
    And kazix raises the versions on "unshare" from "main"
    And kazix checks "unshare" against "main"
    And kazix accepts it

  @scenario:kazix-cli-release-refuses-an-unfilled-note @i0
  Scenario: kazix release refuses a note that names no package rather than consume it
    Given the branch "share" adds only the unfilled note "share-a-route"
    And the release "0.1.1" is written for the note "share-a-route" with the screenshot "share.png"
    And the screenshot "share.png" is the fixture "screenshot.png"
    When kazix refuses the release
    Then kazix exits 1, naming "share-a-route"

  @scenario:kazix-cli-releases-the-pending-notes @i0
  Scenario: kazix release raises the app and consumes the notes its written release lists
    Given "main" holds the pending note "share-a-route" moving "app minor"
    And the release "0.2.0" is written for the note "share-a-route" with the screenshot "share.png"
    And the screenshot "share.png" is the fixture "screenshot.png"
    When kazix accepts the release
    Then the app's manifest holds "0.2.0"
    And the note "share-a-route" is gone
    And the application's module for the release "0.2.0" sizes its screenshot at 48 by 30

  @scenario:kazix-cli-releases-each-language @i0
  Scenario: kazix release writes the application's module of each language the release is written in
    Given "main" writes its releases in "fr" too, from "0.2.0"
    And "main" holds the pending note "share-a-route" moving "app minor"
    And the release "0.2.0" is written for the note "share-a-route" with the screenshot "share.png"
    And the "fr" version of the release "0.2.0" is titled "Partagez vos routes", recording the source kazix release-source prints
    When kazix accepts the release
    Then the application's module for the release "0.2.0" in "fr" is titled "Partagez vos routes"

  @scenario:kazix-cli-refuses-a-release-missing-a-language @i0
  Scenario: kazix release refuses a release without a language the repository writes in
    Given "main" writes its releases in "fr" too, from "0.2.0"
    And "main" holds the pending note "share-a-route" moving "app minor"
    And the release "0.2.0" is written for the note "share-a-route" with the screenshot "share.png"
    When kazix refuses the release
    Then kazix exits 1, naming "release.fr.md is missing"

  @scenario:kazix-cli-tags-the-commit-that-added-the-release @i0
  Scenario: A release is published at the commit that added it, even after a later merge
    Given "main" holds the pending note "share-a-route" moving "app minor"
    And the release "0.2.0" is written for the note "share-a-route" with the screenshot "share.png"
    And the screenshot "share.png" weighs 2 MB
    And kazix accepts the release
    And the release is committed on "main"
    And "main" then changes "src/later.ts" without a note
    And the deployed build holds the modules of "0.2.0"
    When kazix creates the GitHub releases of "main"
    Then GitHub creates the release "v0.2.0" at the commit that added it, titled "Release 0.2.0"
    And the release uploads "share.png" and links it from the body

  @scenario:kazix-cli-publishes-every-release-a-deploy-ships @i0
  Scenario: A production deploy that ships two releases publishes both, oldest first
    Given "main" holds the pending note "share-a-route" moving "app minor"
    And the release "0.2.0" is written for the note "share-a-route" with the screenshot "share.png"
    And kazix accepts the release
    And the release is committed on "main"
    And "main" holds the pending note "faster-search" moving "app minor"
    And the release "0.3.0" is written for the note "faster-search" with the screenshot "search.png"
    And kazix accepts the release
    And the release is committed on "main"
    And the deployed build holds the modules of "0.2.0, 0.3.0"
    When kazix creates the GitHub releases of "main"
    Then GitHub creates the releases "v0.2.0, v0.3.0"

  @scenario:kazix-cli-publishes-only-what-github-lacks @i0
  Scenario: A deploy publishes only the releases GitHub does not have yet
    Given "main" holds the pending note "share-a-route" moving "app minor"
    And the release "0.2.0" is written for the note "share-a-route" with the screenshot "share.png"
    And kazix accepts the release
    And the release is committed on "main"
    And GitHub already has the release "v0.2.0"
    And "main" holds the pending note "faster-search" moving "app minor"
    And the release "0.3.0" is written for the note "faster-search" with the screenshot "search.png"
    And kazix accepts the release
    And the release is committed on "main"
    And the deployed build holds the modules of "0.2.0, 0.3.0"
    When kazix creates the GitHub releases of "main"
    Then GitHub creates the releases "v0.3.0"

  @scenario:kazix-cli-follows-a-corrected-release @i0
  Scenario: A release corrected after it shipped brings its GitHub release along at the next deploy, once
    Given "main" holds the pending note "share-a-route" moving "app minor"
    And the release "0.2.0" is written for the note "share-a-route" with the screenshot "share.png"
    And kazix accepts the release
    And the release is committed on "main"
    And the deployed build holds the modules of "0.2.0"
    And kazix creates the GitHub releases of "main"
    And "main" corrects the release "0.2.0" to say "Publish it from the route's result page."
    And "main" corrects the release "0.2.0", showing "share-sharper.png" in place of "share.png"
    When kazix creates the GitHub releases of "main"
    Then GitHub's release "v0.2.0" reads "Publish it from the route's result page."
    And GitHub's release "v0.2.0" holds only "share-sharper.png"
    And kazix changes nothing on GitHub when it runs again on "main"

  @scenario:kazix-cli-corrects-no-release-the-deployed-build-lacks @i0
  Scenario: A correction does not reach GitHub from a build that does not show the release
    Given "main" holds the pending note "share-a-route" moving "app minor"
    And the release "0.2.0" is written for the note "share-a-route" with the screenshot "share.png"
    And kazix accepts the release
    And the release is committed on "main"
    And the deployed build holds the modules of "0.2.0"
    And kazix creates the GitHub releases of "main"
    And "main" corrects the release "0.2.0" to say "Publish it from the route's result page."
    And production is then deployed from a build without release modules
    When kazix tries to create the GitHub releases of "main"
    Then kazix exits 1, naming ".kazix/releases/0.2.0/release.md"
    And GitHub's release "v0.2.0" reads "Publish it from the result page."

  @scenario:kazix-cli-refuses-a-release-the-deployed-build-lacks @i0
  Scenario: A release the deployed build cannot show in What's new gets no GitHub release
    Given "main" holds the pending note "share-a-route" moving "app minor"
    And the release "0.2.0" is written for the note "share-a-route" with the screenshot "share.png"
    And kazix accepts the release
    And the release is committed on "main"
    And "main" holds the pending note "faster-search" moving "app minor"
    And the release "0.3.0" is written for the note "faster-search" with the screenshot "search.png"
    And kazix accepts the release
    And the release is committed on "main"
    And the deployed build holds the modules of "0.2.0"
    When kazix tries to create the GitHub releases of "main"
    Then kazix exits 1, naming "holds no module for 0.3.0"
    And GitHub creates the releases "v0.2.0"

  @scenario:kazix-cli-refuses-to-pass-over-an-unreadable-release @i0
  Scenario: A deploy that ships a release kazix cannot read fails, naming it
    Given "main" holds a release "0.3.0" kazix cannot read
    When kazix tries to create the GitHub releases of "main"
    Then kazix exits 1, naming ".kazix/releases/0.3.0/release.md"

  @scenario:kazix-cli-refuses-a-release-beside-an-unreadable-one @i0
  Scenario: kazix release refuses, changing nothing, when a release it already holds cannot be read
    Given "main" holds the pending note "share-a-route" moving "app minor"
    And "main" holds a release "0.1.0" kazix cannot read
    And the release "0.2.0" is written for the note "share-a-route" with the screenshot "share.png"
    When kazix refuses the release
    Then kazix exits 1, naming ".kazix/releases/0.1.0/release.md"
    And the app's manifest holds "0.1.0"
    And the note "share-a-route" is still pending

  @scenario:kazix-cli-puts-back-a-release-it-cannot-finish @i0
  Scenario: kazix release that cannot write the application's copy leaves the versions and notes as they were
    Given "main" holds the pending note "share-a-route" moving "app minor"
    And the release "0.2.0" is written for the note "share-a-route" with the screenshot "share.png"
    And the application's module for the release "0.2.0" cannot be written
    When kazix refuses the release
    Then the app's manifest holds "0.1.0"
    And the note "share-a-route" is still pending
    And kazix exits 1, naming "src/releases/0.2.0.generated.ts"

  @scenario:kazix-cli-flushes-large-piped-pending-output @i3
  Scenario: kazix pending flushes piped JSON output larger than the pipe buffer before exiting 0
    Given "main" holds the pending note "large-release-note" with 512 KiB of details
    When kazix lists the pending notes
    Then kazix exits 0 with valid JSON holding the complete 512 KiB note "large-release-note"
