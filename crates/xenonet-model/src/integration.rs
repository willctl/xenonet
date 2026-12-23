//! What XenoNet keeps about each thing it integrates with (`integration/v1`):
//! a harness, a desktop app, a provider's API, a protocol, a tool or a
//! library, the versions it was verified with, and the files that depend on
//! each part of it. One file each, `integrations/<id>/integration.json`,
//! which `scripts/integrations.mjs` reads (docs/guide/integration-upkeep.md).

use crate::schema::{Document, Nullable};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

crate::tag!(pub IntegrationTag = "integration/v1");

// A day, YYYY-MM-DD.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
#[serde(transparent)]
pub struct Day(#[schemars(regex(pattern = r"^\d{4}-\d{2}-\d{2}$"))] pub String);

// What sort of thing it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
#[serde(rename_all = "lowercase")]
pub enum IntegrationKind {
    Harness,
    Desktop,
    Provider,
    Protocol,
    Tool,
    Library,
}

// Where its newest version is read from. `manual` has no feed: a person
// looks at `page`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
#[serde(rename_all = "lowercase")]
pub enum Registry {
    Npm,
    Pypi,
    Crates,
    Github,
    Git,
    Manual,
}

// How a surface was checked, strongest first: the program was run, its
// published package was read, its documentation was read, or a sample
// recorded earlier was used.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
#[serde(rename_all = "lowercase")]
pub enum How {
    Live,
    Package,
    Docs,
    Recorded,
}

// One package, repository or page XenoNet follows for new versions.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct Upstream {
    /// Its name in the registry: a package, a crate, owner/repo on GitHub, or a git URL
    #[schemars(length(min = 1))]
    pub name: String,
    /// The GitHub repository, owner/repo, when the name isn't it
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    /// Where its newest version is read from; manual has no feed, so a person looks at the page
    pub registry: Registry,
    /// The release channel XenoNet follows: latest unless the registry names others (an npm dist-tag, a git branch), or a line of versions such as 5.x
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<String>,
    /// The version XenoNet was verified with, or null when none could be. For a dependency, the version the lockfile has; for a git pin, the revision or its version
    pub verified: Nullable<String>,
    /// The day it was verified, as YYYY-MM-DD, or null when it never was
    pub checked: Nullable<Day>,
    /// The page a person reads for new versions
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
    /// Why XenoNet stays behind the newest version on purpose, when it does
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held: Option<String>,
}

// One part of it XenoNet depends on: a protocol, a file format, its flags.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Surface {
    #[schemars(length(min = 1))]
    pub name: String,
    /// How it was checked: live (the program was run), package (its published package was read), docs, or recorded (a sample taken earlier)
    pub how: How,
    /// The files and folders of XenoNet that depend on it, from the repository's root
    #[schemars(length(min = 1))]
    pub used: Vec<String>,
    /// The snapshot of what XenoNet depends on, inside the integration's folder
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<String>,
    /// Where the snapshot or the facts came from: a command, a file in a package, a page
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// The version it was checked at, or null when it couldn't be
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified: Option<String>,
}

/// `integration/v1`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Integration {
    pub schema: IntegrationTag,
    /// Its folder's name under integrations/
    #[schemars(regex(pattern = r"^[a-z0-9][a-z0-9-]*$"))]
    pub id: String,
    #[schemars(length(min = 1))]
    pub name: String,
    pub kind: IntegrationKind,
    /// The files and folders of XenoNet that own what is particular to it, from the repository's root
    pub owner: Vec<String>,
    /// What XenoNet follows for new versions, the main one first
    #[schemars(length(min = 1))]
    pub upstream: Vec<Upstream>,
    /// The parts of it XenoNet depends on
    pub surfaces: Vec<Surface>,
    /// The oldest version XenoNet supports, or null when that isn't known
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minimum: Option<String>,
    /// What couldn't be checked, and how to check it
    pub unverified: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
}

impl Document for Integration {
    const ID: &'static str = "integration/v1";
    const TITLE: &'static str = "An integration";
    const DESCRIPTION: &'static str = "What XenoNet keeps about one thing it integrates with (integrations/<id>/integration.json): the versions it was verified with, where new ones are published, the parts of it XenoNet depends on and the files that do.";
}

/// The documents this module writes.
pub const DOCUMENTS: &[crate::schema::Writer] = &[crate::schema::file::<Integration>];
