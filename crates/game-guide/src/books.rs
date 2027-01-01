//! Which documents of the repository belong to which guide of the reading site,
//! in reading order. A new document has to be added here; the test
//! `every_document_has_its_place` names one that was forgotten.
//!
//! The admin site carries the guides for staff in its program. The guide for
//! developers is only part of the static build, which reads the files.

use crate::markdown;
use crate::site::{Book, Group};

/// Files that are not part of a guide are linked here.
pub const REPOSITORY: &str = "https://github.com/supermarsx/universus/blob/main/";

/// Path from the root of the repository, and what the document is about.
type Files = &'static [(&'static str, &'static str)];

pub struct Plan {
    pub id: &'static str,
    pub title: &'static str,
    pub lead: &'static str,
    pub groups: &'static [(&'static str, Files)],
}

pub const MODERATOR: Plan = Plan {
    id: "moderator",
    title: "Moderator guide",
    lead: "For those who keep the game friendly: reports, chats, names, mutes, warnings, bans and appeals.",
    groups: &[
        (
            "Before you start",
            &[
                ("docs/moderator-guide/README.md", "What moderators do, in which spirit, and how a day looks."),
                ("docs/moderator-guide/roles.md", "What each role may see and do."),
                ("docs/moderator-guide/signing-in.md", "The first time, the second factor, and when you are locked out."),
            ],
        ),
        (
            "The daily work",
            &[
                ("docs/moderator-guide/reports.md", "Taking a case, notes, reading what was reported, deciding."),
                ("docs/moderator-guide/sanctions.md", "Warnings, mutes and bans: which one, how long, and what the player is told."),
                ("docs/moderator-guide/anti-cheat.md", "Reading evidence, confirming and dismissing findings."),
                ("docs/moderator-guide/appeals.md", "Looking at a ban a second time."),
            ],
        ),
        (
            "Doing it well",
            &[
                ("docs/moderator-guide/hard-cases.md", "Cases that are not clear, and how to judge them fairly."),
                ("docs/moderator-guide/wording.md", "Reasons and notes to take as a pattern."),
                ("docs/moderator-guide/privacy.md", "What you never copy or share, conflicts of interest, and the audit log."),
                ("docs/moderator-guide/passing-on.md", "When a case is not yours, and who takes it."),
            ],
        ),
    ],
};

pub const STAFF: Plan = Plan {
    id: "staff",
    title: "Admin guide",
    lead: "For everybody who works on the admin site.",
    groups: &[(
        "",
        &[
            (
                "docs/private-servers.md",
                "Server directory, rules and how to submit a listing.",
            ),
            (
                "docs/seasonal-play-and-helpbot.md",
                "Seasonal play and the Help chat assistant.",
            ),
            (
                "docs/shop-grants-and-events.md",
                "Granting shop items and scheduling events.",
            ),
            (
                "docs/admin-guide.md",
                "The admin site page by page, and how common tasks are done.",
            ),
            (
                "docs/assistants.md",
                "Assistants for players and for staff, and what they may do.",
            ),
        ],
    )],
};

pub const SERVER: Plan = Plan {
    id: "server",
    title: "Guide for server admins",
    lead: "For the person who runs Universus on a server for real players.",
    groups: &[
        (
            "Setting up",
            &[
                (
                    "docs/server-admin/README.md",
                    "Where to begin, how to read the commands, and what comes back regularly.",
                ),
                (
                    "docs/standalone.md",
                    "Start a solo colony or choose a multiplayer deployment.",
                ),
                (
                    "docs/ghcr.md",
                    "Deploy prebuilt Docker images for a specific commit.",
                ),
                (
                    "docs/server-admin/install.md",
                    "What you need, the installation, the first administrator, the first universe.",
                ),
                (
                    "docs/server-admin/reverse-proxy.md",
                    "TLS in front of the game.",
                ),
                (
                    "docs/server-admin/settings.md",
                    "Every setting, its default and what it does.",
                ),
                (
                    "docs/server-admin/consumer-support.md",
                    "Review requests for refunds, withdrawal and data access.",
                ),
                (
                    "docs/server-admin/providers.md",
                    "Mail, SMS, payments, sign-in through other sites and the rest.",
                ),
                (
                    "docs/server-admin/backups.md",
                    "Making them, copying them elsewhere, and restoring.",
                ),
                (
                    "docs/before-launch.md",
                    "What only the owner can supply or decide before players come.",
                ),
            ],
        ),
        (
            "Running it",
            &[
                (
                    "docs/server-admin/command.md",
                    "One command for installing, updating, going back and the daily work.",
                ),
                (
                    "docs/server-admin/staff.md",
                    "The address of the admin site, roles, and staff who are locked out.",
                ),
                (
                    "docs/server-admin/universes.md",
                    "New universes, several database servers, moving a universe.",
                ),
                (
                    "docs/server-admin/monitoring.md",
                    "What to look at, alerts, logs.",
                ),
                (
                    "docs/server-admin/upgrade.md",
                    "A new version, and the way back.",
                ),
                (
                    "docs/server-admin/capacity.md",
                    "What to change when it gets slow.",
                ),
                (
                    "docs/server-admin/keys.md",
                    "Replacing passwords, keys and tokens; secret files.",
                ),
                (
                    "docs/server-admin/privacy.md",
                    "What the law asks of you and what the game does for it.",
                ),
                (
                    "docs/communications-delivery.md",
                    "How email and SMS are sent, repeated and blocked.",
                ),
                (
                    "docs/server-admin/troubleshooting.md",
                    "Symptom, check, cure.",
                ),
            ],
        ),
    ],
};

pub const DEVELOPER: Plan = Plan {
    id: "developer",
    title: "Guide for developers",
    lead: "How Universus is built, and the rules it has to follow.",
    groups: &[
        (
            "How it is built",
            &[
                ("docs/development.md", "Build, change and test Universus."),
                (
                    "docs/local-multiplayer.md",
                    "Set up a multiplayer trial with Docker Compose.",
                ),
                (
                    "docs/architecture.md",
                    "Programs, data, how they fit together, and rules for changes.",
                ),
                (
                    "specification/spec-rust-backend.md",
                    "The rules for the services.",
                ),
                (
                    "specification/spec-rust-crate-partition.md",
                    "Which crate does what.",
                ),
                (
                    "specification/spec-rust-route-ownership.md",
                    "Which program answers which address.",
                ),
                (
                    "docs/planet-visual-renderer.md",
                    "How the pictures of planets are made.",
                ),
                (
                    "docs/json-dev-mode.md",
                    "Why it does not run without PostgreSQL.",
                ),
            ],
        ),
        (
            "What it has to do",
            &[
                (
                    "specification/spec.md",
                    "The specification: aims, numbers of requirements, and the parts.",
                ),
                (
                    "specification/spec-game-rules.md",
                    "Every rule of the game.",
                ),
                (
                    "specification/spec-moon-mechanics.md",
                    "Moons, phalanx, gates and their destruction.",
                ),
                (
                    "specification/spec-features.md",
                    "Pages and functions around the game.",
                ),
                (
                    "specification/spec-i18n-a11y.md",
                    "Languages and accessibility.",
                ),
                (
                    "specification/test-scenarios.md",
                    "Scenarios that have to work.",
                ),
                (
                    "specification/release-notes.md",
                    "Release checks and outstanding reviews.",
                ),
                (
                    "specification/acceptance-2026-12-26.md",
                    "December load results, open checks and reproduction steps.",
                ),
                (
                    "specification/requirement-tests.md",
                    "The test of each requirement.",
                ),
                (
                    "specification/spec-history.md",
                    "The first design and what became of it.",
                ),
            ],
        ),
    ],
};

/// The guides that the admin site shows.
pub const FOR_STAFF: [&Plan; 3] = [&MODERATOR, &STAFF, &SERVER];

macro_rules! embedded {
    ($($path:literal)+) => {
        /// A document of [`FOR_STAFF`] as it was when the program was built.
        pub fn embedded(path: &str) -> Option<String> {
            match path {
                $($path => Some(include_str!(concat!("../../../", $path)).to_string()),)+
                _ => None,
            }
        }
    };
}

embedded!(
    "docs/moderator-guide/README.md"
    "docs/moderator-guide/roles.md"
    "docs/moderator-guide/signing-in.md"
    "docs/moderator-guide/reports.md"
    "docs/moderator-guide/sanctions.md"
    "docs/moderator-guide/anti-cheat.md"
    "docs/moderator-guide/appeals.md"
    "docs/moderator-guide/hard-cases.md"
    "docs/moderator-guide/wording.md"
    "docs/moderator-guide/privacy.md"
    "docs/moderator-guide/passing-on.md"
    "docs/private-servers.md"
    "docs/seasonal-play-and-helpbot.md"
    "docs/shop-grants-and-events.md"
    "docs/admin-guide.md"
    "docs/assistants.md"
    "docs/server-admin/README.md"
    "docs/standalone.md"
    "docs/ghcr.md"
    "docs/server-admin/install.md"
    "docs/server-admin/reverse-proxy.md"
    "docs/server-admin/settings.md"
    "docs/server-admin/consumer-support.md"
    "docs/server-admin/providers.md"
    "docs/server-admin/backups.md"
    "docs/before-launch.md"
    "docs/server-admin/command.md"
    "docs/server-admin/staff.md"
    "docs/server-admin/universes.md"
    "docs/server-admin/monitoring.md"
    "docs/server-admin/upgrade.md"
    "docs/server-admin/capacity.md"
    "docs/server-admin/keys.md"
    "docs/server-admin/privacy.md"
    "docs/communications-delivery.md"
    "docs/server-admin/troubleshooting.md"
);

impl Plan {
    pub fn files(&self) -> impl Iterator<Item = &'static str> {
        self.groups
            .iter()
            .flat_map(|(_, files)| files.iter().map(|(path, _)| *path))
    }

    /// Reads its documents. `all` are the guides of the same site: links into
    /// them stay in the site, other links lead to the repository.
    pub fn book(
        &self,
        all: &[&Plan],
        read: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Book, Vec<String>> {
        let known: Vec<_> = all.iter().flat_map(|plan| plan.files()).collect();
        let mut wrong = Vec::new();
        let mut groups = Vec::new();
        for (title, files) in self.groups {
            let mut pages = Vec::new();
            for (path, summary) in *files {
                let Some(source) = read(path) else {
                    wrong.push(format!("{path} is missing"));
                    continue;
                };
                // The example screenshot is a repository and standalone-site asset.
                // Leave the in-game text renderer's rejection of arbitrary images intact.
                let source = if *path == "docs/moderator-guide/README.md" {
                    source.replace("![The admin Players page with account filters and a sortable list of sample players](../images/admin-players.webp)", "")
                } else {
                    source
                };
                let link = |target: &str| resolve(path, target, &known);
                match markdown::page(&id_of(path), summary, &source, &link) {
                    Ok(page) => pages.push(page),
                    Err(errors) => wrong.extend(errors),
                }
            }
            groups.push(Group {
                title: (*title).to_string(),
                pages,
            });
        }
        if !wrong.is_empty() {
            return Err(wrong);
        }
        Ok(Book {
            id: self.id.to_string(),
            title: self.title.to_string(),
            lead: self.lead.to_string(),
            language: "en-US".to_string(),
            groups,
        })
    }
}

/// `docs/server-admin/README.md` becomes `server-admin/start`.
fn id_of(path: &str) -> String {
    let id = path.strip_prefix("docs/").unwrap_or(path);
    let id = id.strip_suffix(".md").unwrap_or(id);
    match id.strip_suffix("README") {
        Some(directory) => format!("{directory}start"),
        None => id.to_string(),
    }
}

fn resolve(from: &str, target: &str, known: &[&str]) -> Result<String, String> {
    if target.starts_with("https://") || target.starts_with("mailto:") {
        return Ok(target.to_string());
    }
    if target.starts_with('/') || target.contains("://") {
        return Err(format!("{target} is no link for a document"));
    }
    let (file, section) = target.split_once('#').unwrap_or((target, ""));
    let mut path: Vec<&str> = from.split('/').collect();
    if !file.is_empty() {
        path.pop();
        for part in file.split('/') {
            match part {
                "." | "" => {}
                ".." => {
                    if path.pop().is_none() {
                        return Err(format!("{target} leaves the repository"));
                    }
                }
                part => path.push(part),
            }
        }
    }
    let path = path.join("/");
    let section = if section.is_empty() {
        String::new()
    } else {
        format!("#{section}")
    };
    if let Some(chapter) = path.strip_prefix("docs/player-guide/") {
        // Its sections have other ids there, the same in every language.
        if !section.is_empty() {
            return Err(format!("{target}: link to the chapter, not to a section"));
        }
        let chapter = chapter.trim_end_matches(".md");
        return Ok(match chapter {
            "README" => format!("{}player", crate::site::SCHEME),
            chapter => format!("{}player/{chapter}", crate::site::SCHEME),
        });
    }
    if known.contains(&path.as_str()) {
        return Ok(format!("{}{}{section}", crate::site::SCHEME, id_of(&path)));
    }
    Ok(format!("{REPOSITORY}{path}{section}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::site::broken_links;
    use std::path::Path;

    const ALL: [&Plan; 4] = [&MODERATOR, &STAFF, &SERVER, &DEVELOPER];

    fn root() -> &'static Path {
        Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
    }

    fn read(path: &str) -> Option<String> {
        std::fs::read_to_string(root().join(path)).ok()
    }

    /// UIX-034: a broken link, a missing page or something that the reader does
    /// not know fails here.
    #[test]
    fn every_guide_can_be_read_and_every_link_leads_somewhere() {
        for plans in [&ALL[..], &FOR_STAFF[..]] {
            let books: Vec<_> = plans
                .iter()
                .map(|plan| {
                    plan.book(plans, &read)
                        .unwrap_or_else(|wrong| panic!("{}", wrong.join("\n")))
                })
                .collect();
            let broken: Vec<_> = broken_links(&books.iter().collect::<Vec<_>>())
                .into_iter()
                .filter(|link| match link.split_once(": player") {
                    Some((_, chapter)) => {
                        let id = chapter.trim_start_matches('/').split('#').next().unwrap();
                        !id.is_empty() && !crate::chapters().any(|chapter| chapter == id)
                    }
                    None => true,
                })
                .collect();
            assert!(broken.is_empty(), "{}", broken.join("\n"));
        }
    }

    #[test]
    fn the_program_has_the_documents_for_staff() {
        for path in FOR_STAFF.iter().flat_map(|plan| plan.files()) {
            assert_eq!(embedded(path), read(path), "{path}");
        }
        assert_eq!(embedded("docs/architecture.md"), None);
    }

    #[test]
    fn every_document_has_its_place() {
        let known: Vec<_> = ALL.iter().flat_map(|plan| plan.files()).collect();
        let left_out = [
            // The index, and a list of old names.
            "docs/README.md",
            "docs/DEPLOYMENT.md",
            // It names the thresholds of the checks, which ANT-020 keeps from
            // players. Developers find it in the repository.
            "specification/spec-accounts-admin.md",
        ];
        for directory in [
            "docs",
            "docs/server-admin",
            "docs/moderator-guide",
            "specification",
        ] {
            for file in std::fs::read_dir(root().join(directory)).unwrap() {
                let name = file.unwrap().file_name().into_string().unwrap();
                let path = format!("{directory}/{name}");
                if name.ends_with(".md") && !left_out.contains(&path.as_str()) {
                    assert!(known.contains(&path.as_str()), "{path} is in no guide");
                }
            }
        }
    }

    #[test]
    fn links_stay_in_the_site_or_lead_to_the_repository() {
        let known = ["docs/a.md", "docs/x/README.md", "docs/x/b.md"];
        for (target, address) in [
            ("b.md#c", "guide:x/b#c"),
            ("#c", "guide:x/start#c"),
            ("../a.md", "guide:a"),
            ("README.md", "guide:x/start"),
            ("https://a.test/b", "https://a.test/b"),
            ("../player-guide/fleets.md", "guide:player/fleets"),
            ("../player-guide/README.md", "guide:player"),
        ] {
            let found = resolve("docs/x/README.md", target, &known);
            assert_eq!(found.as_deref(), Ok(address), "{target}");
        }
        let outside = resolve("docs/a.md", "../readme.md#b", &known).unwrap();
        assert_eq!(outside, format!("{REPOSITORY}readme.md#b"));
        for wrong in ["/etc", "http://a.test", "../../x.md", "player-guide/a.md#b"] {
            assert!(resolve("docs/a.md", wrong, &known).is_err(), "{wrong}");
        }
    }
}
