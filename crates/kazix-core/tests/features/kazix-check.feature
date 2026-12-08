@node-test
Feature: Every branch carries notes that account for what it changes
  kazix.json names a repository's packages. A branch is integrated only with a
  note naming every package it changes and how far it moves each one, so a
  release can be written from the notes alone. A package versioned on the
  branch is raised to exactly what its notes ask; a package versioned at
  release stays where it is until a release consumes the notes.

  Background:
    Given a repository whose solver is at "0.1.0" and whose app is at "0.1.0"

  @scenario:kazix-accepts-a-covered-branch @i0
  Scenario: A branch whose notes name every package it changes is accepted
    Given the branch changes "workers/shares/route.ts"
    And the branch changes "src/route-speed.ts"
    And the branch changes ".github/workflows/candidate.yml"
    And the branch adds the "feature" note "share-a-route" moving "worker minor, app minor"
    When the branch is checked
    Then the branch is accepted

  @scenario:kazix-refuses-a-branch-without-a-note @i0
  Scenario: A branch without a note is refused
    Given the branch changes "src/route-speed.ts"
    When the branch is checked
    Then the check refuses it, naming ".kazix/notes/"

  @scenario:kazix-refuses-an-uncovered-package @i0
  Scenario: A branch that changes a package its notes do not name is refused
    Given the branch changes "workers/shares/route.ts"
    And the branch changes "src/route-speed.ts"
    And the branch adds the "feature" note "share-a-route" moving "app minor"
    When the branch is checked
    Then the check refuses it, naming "worker"

  @scenario:kazix-accepts-a-file-in-a-derived-directory @i3
  Scenario: A file in a directory of derived files moves under the note of the change that moved it
    Given the branch changes "workers/shares/route.ts"
    And the branch changes "build/traced/shares.yml"
    And the branch adds the "fix" note "share-a-route" moving "worker patch"
    When the branch is checked
    Then the branch is accepted

  @scenario:kazix-refuses-an-unknown-package @i0
  Scenario: A note naming a package kazix.json does not configure is refused
    Given the branch changes "src/route-speed.ts"
    And the branch adds the "fix" note "faster-routes" moving "app patch, inventory patch"
    When the branch is checked
    Then the check refuses it, naming "inventory"

  @scenario:kazix-refuses-an-unknown-note-key @i0
  Scenario: A note with a key kazix does not read is refused, so a typo cannot drop a field silently
    Given the branch changes "src/route-speed.ts"
    And the branch adds the note "faster-routes":
      """
      { "summary": "Routes are faster.", "kind": "fix", "changes": { "app": "patch" }, "detials": "typo" }
      """
    When the branch is checked
    Then the check refuses it, naming "detials"

  @scenario:kazix-refuses-removing-a-pending-note @i0
  Scenario: A branch that removes another branch's pending note is refused
    Given the branch changes "src/route-speed.ts"
    And the branch adds the "fix" note "faster-routes" moving "app patch"
    And the branch removes the pending note "slug-words"
    When the branch is checked
    Then the check refuses it, naming "slug-words"

  @scenario:kazix-accepts-a-dropped-pending-note @i0
  Scenario: A branch whose note drops another branch's pending note may remove it
    Given the branch changes "src/route-speed.ts"
    And the branch adds the "fix" note "faster-routes" moving "app patch" and dropping "slug-words"
    And the branch removes the pending note "slug-words"
    When the branch is checked
    Then the branch is accepted

  @scenario:kazix-refuses-a-drop-the-branch-keeps @i0
  Scenario: A note that drops a pending note the branch keeps is refused
    Given the branch changes "src/route-speed.ts"
    And the pending note "slug-words" moves "app patch"
    And the branch adds the "fix" note "faster-routes" moving "app patch" and dropping "slug-words"
    When the branch is checked
    Then the check refuses it, naming "slug-words"

  @scenario:kazix-accepts-a-raised-branch-package @i0
  Scenario: A solver change raised to the version its note asks is accepted
    Given the branch changes "solver/src/search.rs"
    And the branch adds the "improvement" note "faster-search" moving "solver minor"
    And the branch raises the solver to "0.2.0"
    When the branch is checked
    Then the branch is accepted

  @scenario:kazix-refuses-an-unraised-branch-package @i0
  Scenario: A solver change left at its old version is refused
    Given the branch changes "solver/src/search.rs"
    And the branch adds the "improvement" note "faster-search" moving "solver minor"
    When the branch is checked
    Then the check refuses it, naming "solver"

  @scenario:kazix-refuses-a-manifest-change-beyond-its-version @i0
  Scenario: A version file changed beyond its version answers to the package that owns it
    Given the branch adds a dependency to the solver's manifest
    And the branch changes "src/route-speed.ts"
    And the branch adds the "fix" note "faster-routes" moving "app patch"
    When the branch is checked
    Then the check refuses it, naming "solver"

  @scenario:kazix-refuses-moving-a-release-package-early @i0
  Scenario: A branch that raises the app's version before a release is refused
    Given the branch changes "src/route-speed.ts"
    And the branch adds the "fix" note "faster-routes" moving "app patch"
    And the branch raises the app to "0.1.1"
    When the branch is checked
    Then the check refuses it, naming "0.1.1"
