@node-test
Feature: kazix reads and rewrites a version wherever a repository keeps it
  A package's version can live in JSON, TOML, a Cargo lockfile, or any text a
  pattern finds. kazix reads it there and rewrites only the version, leaving
  every other byte as it was.

  @scenario:kazix-versions/json @i0
  Scenario: A version at a nested JSON key, where another key ends the same way
    Given a version file:
      | format | json         |
      | path   | package.json |
      | key    | app.version  |
    And it reads:
      """
      {
        "other": { "version": "0.1.0" },
        "app": { "version": "0.1.0" }
      }
      """
    Then it holds the version "0.1.0"
    When kazix writes the version "0.2.0"
    Then the file reads:
      """
      {
        "other": { "version": "0.1.0" },
        "app": { "version": "0.2.0" }
      }
      """

  @scenario:kazix-versions/toml @i0
  Scenario: A version in a TOML table, beside a dependency that has one too
    Given a version file:
      | format | toml |
      | path | Cargo.toml |
      | table | package |
      | key | version |
    And it reads:
      """
      [package]
      version = "0.1.0"

      [dependencies]
      serde = { version = "1.0.0" }
      """
    Then it holds the version "0.1.0"
    When kazix writes the version "0.2.0"
    Then the file reads:
      """
      [package]
      version = "0.2.0"

      [dependencies]
      serde = { version = "1.0.0" }
      """

  @scenario:kazix-versions/cargo-lock @i0
  Scenario: A version in one package of a Cargo lockfile
    Given a version file:
      | format | cargo-lock |
      | path | Cargo.lock |
      | package | solver |
    And it reads:
      """
      [[package]]
      name = "serde"
      version = "0.1.0"

      [[package]]
      name = "solver"
      version = "0.1.0"
      """
    Then it holds the version "0.1.0"
    When kazix writes the version "0.2.0"
    Then the file reads:
      """
      [[package]]
      name = "serde"
      version = "0.1.0"

      [[package]]
      name = "solver"
      version = "0.2.0"
      """

  @scenario:kazix-versions/pattern @i0
  Scenario: A version a pattern finds, where the same text appears earlier in the match
    Given a version file:
      | format  | pattern                                         |
      | path    | version.ts                                      |
      | pattern | since 0\\.1\\.0, VERSION = "(?<version>[^"]+)"  |
    And it reads:
      """
      // since 0.1.0, VERSION = "0.1.0"
      """
    Then it holds the version "0.1.0"
    When kazix writes the version "0.2.0"
    Then the file reads:
      """
      // since 0.1.0, VERSION = "0.2.0"
      """
