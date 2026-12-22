/* eslint-disable */
// Generated from kazix-core Config JSON Schema (`for_serialize()`). Do not edit by hand.

/**
 * This interface was referenced by `KazixConfig`'s JSON-Schema
 * via the `definition` "BumpTiming".
 */
export type BumpTiming = "branch" | "release";
/**
 * This interface was referenced by `KazixConfig`'s JSON-Schema
 * via the `definition` "VersionFile".
 */
export type VersionFile =
  | {
      format: "json";
      path: string;
      key: string;
    }
  | {
      format: "toml";
      path: string;
      table: string;
      key: string;
    }
  | {
      format: "cargo-lock";
      path: string;
      package: string;
      optional: boolean;
    }
  | {
      format: "yaml";
      path: string;
      key: string;
    }
  | {
      format: "xml";
      path: string;
      xpath: string;
    }
  | {
      format: "pattern";
      path: string;
      pattern: string;
    };
/**
 * This interface was referenced by `KazixConfig`'s JSON-Schema
 * via the `definition` "Publish".
 */
export type Publish = "none" | "tag" | "draft" | "release";
/**
 * This interface was referenced by `KazixConfig`'s JSON-Schema
 * via the `definition` "ReleaseMode".
 */
export type ReleaseMode = "authored" | "deterministic";
/**
 * This interface was referenced by `KazixConfig`'s JSON-Schema
 * via the `definition` "CascadeBump".
 */
export type CascadeBump = "patch" | "minor" | "none";
/**
 * This interface was referenced by `KazixConfig`'s JSON-Schema
 * via the `definition` "VersionGroupMode".
 */
export type VersionGroupMode = "fixed" | "linked";
/**
 * This interface was referenced by `KazixConfig`'s JSON-Schema
 * via the `definition` "ReleaseSource".
 */
export type ReleaseSource = "notes" | "commits" | "notes-or-commits";
/**
 * This interface was referenced by `KazixConfig`'s JSON-Schema
 * via the `definition` "BreakingChanges".
 */
export type BreakingChanges = "section" | "inline";
/**
 * This interface was referenced by `KazixConfig`'s JSON-Schema
 * via the `definition` "CommitBump".
 */
export type CommitBump = "major" | "minor" | "patch" | "none";
/**
 * This interface was referenced by `KazixConfig`'s JSON-Schema
 * via the `definition` "NoteKind".
 */
export type NoteKind = "feature" | "improvement" | "fix" | "internal";
/**
 * This interface was referenced by `KazixConfig`'s JSON-Schema
 * via the `definition` "PrStrategy".
 */
export type PrStrategy = "combined" | "per-package";

export interface KazixConfig {
  base: string;
  notes: string;
  releases: string;
  packages: {
    [k: string]: PackageConfig;
  };
  groups: {
    [k: string]: VersionGroupConfig;
  };
  derived: string[];
  release: ReleaseConfig;
  branchCheck: BranchCheckConfig;
  app: AppConfig;
}
/**
 * This interface was referenced by `KazixConfig`'s JSON-Schema
 * via the `definition` "PackageConfig".
 */
export interface PackageConfig {
  displayName?: string | null;
  paths: string[];
  version?: VersionConfig | null;
  dependsOn: string[];
  changelog?: string | null;
  tag?: string | null;
  publish?: Publish | null;
  releaseMode?: ReleaseMode | null;
  preMajor?: PreMajorConfig | null;
  prerelease?: string | null;
  releaseAs?: string | null;
  cascadeBump?: CascadeBump | null;
}
/**
 * This interface was referenced by `KazixConfig`'s JSON-Schema
 * via the `definition` "VersionConfig".
 */
export interface VersionConfig {
  bump: BumpTiming;
  files: VersionFile[];
}
/**
 * This interface was referenced by `KazixConfig`'s JSON-Schema
 * via the `definition` "PreMajorConfig".
 */
export interface PreMajorConfig {
  majorAsMinor: boolean;
  minorAsPatch: boolean;
}
/**
 * This interface was referenced by `KazixConfig`'s JSON-Schema
 * via the `definition` "VersionGroupConfig".
 */
export interface VersionGroupConfig {
  mode: VersionGroupMode;
  packages: string[];
  tag?: string | null;
  publish?: Publish | null;
  replacePackageTags: boolean;
}
/**
 * This interface was referenced by `KazixConfig`'s JSON-Schema
 * via the `definition` "ReleaseConfig".
 */
export interface ReleaseConfig {
  package?: string | null;
  tag?: string | null;
  publish?: Publish | null;
  mode?: ReleaseMode | null;
  source: ReleaseSource;
  breakingChanges: BreakingChanges;
  commitTypes: {
    [k: string]: CommitTypeRule;
  };
  bootstrapSha?: string | null;
  modules?: string | null;
  areas?: string[] | null;
  languages: ReleaseLanguage[];
  postVersionCommand?: string | null;
  preMajor: PreMajorConfig;
  prerelease?: string | null;
  releaseAs?: string | null;
  cascadeBump: CascadeBump;
  draft?: boolean | null;
  prStrategy: PrStrategy;
  templates?: ReleaseTemplates | null;
}
/**
 * This interface was referenced by `KazixConfig`'s JSON-Schema
 * via the `definition` "CommitTypeRule".
 */
export interface CommitTypeRule {
  bump: CommitBump;
  kind: NoteKind;
  section?: string | null;
  hide: boolean;
}
/**
 * This interface was referenced by `KazixConfig`'s JSON-Schema
 * via the `definition` "ReleaseLanguage".
 */
export interface ReleaseLanguage {
  tag: string;
  since: string;
}
/**
 * This interface was referenced by `KazixConfig`'s JSON-Schema
 * via the `definition` "ReleaseTemplates".
 */
export interface ReleaseTemplates {
  changelog?: string | null;
  prTitle?: string | null;
  prBody?: string | null;
}
/**
 * This interface was referenced by `KazixConfig`'s JSON-Schema
 * via the `definition` "BranchCheckConfig".
 */
export interface BranchCheckConfig {
  enabled?: boolean | null;
  skipUnversionedOnly: boolean;
  skipBranches: string[];
  skipAuthors: string[];
  prComment: boolean;
}
/**
 * This interface was referenced by `KazixConfig`'s JSON-Schema
 * via the `definition` "AppConfig".
 */
export interface AppConfig {
  enabled: boolean;
  webhookReleasePr: boolean;
  oidcToken: boolean;
  releaseBranches: string[];
  allowedRefs: string[];
  allowedWorkflows: string[];
}
