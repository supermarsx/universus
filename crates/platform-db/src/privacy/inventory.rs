//! What the game stores about people, and what happens to it.
//!
//! There is one entry for every table of the database, also for those that hold
//! nothing about a person: a new table fails `privacy_inventory_postgres` until
//! someone has decided. The export, the erasure, the daily deletion and the
//! privacy page all read this list, so a decision made here is the behaviour,
//! not a description of it.
//!
//! To add a table: write its entry, name the columns that point to an account
//! in `people` (or `staff`), those that hold what a person wrote or anything
//! that identifies them in `personal`, and every other text, number or JSON
//! column that the test asks for in `codes`.

/// Stands for the account number in every condition below.
pub const SUBJECT: &str = "$1";

/// Whose rows an export contains, and how.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Export {
    /// Every row that meets the condition, without some of its columns.
    Rows {
        section: &'static str,
        own: &'static str,
        without: &'static [&'static str],
    },
    /// A query with one JSONB column, for rows that also describe others.
    Query {
        section: &'static str,
        sql: &'static str,
    },
    /// Not in the export, with the reason that the player may read.
    Nothing(&'static str),
}

/// One step of an erasure. `$1` is the account number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Erase {
    /// Deletes the rows that meet the condition.
    Delete(&'static str),
    /// `SET` list and condition.
    Change(&'static str, &'static str),
    /// Goes with the rows of this table, which refers to it or a trigger of
    /// which removes it.
    With(&'static str),
    /// Done by the erasure itself, which has to do more than one statement.
    BuiltIn(&'static str),
    /// Stays, with the reason. The account number in it then belongs to an
    /// emptied account.
    Kept(&'static str),
}

/// How long a row stays while the account exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keep {
    /// Nothing about a person.
    Always,
    /// As long as the account: the state of the game and the settings.
    Account,
    /// Deleted when the period of the category has passed since `since`, if
    /// `only` holds.
    Months {
        category: Category,
        since: &'static str,
        only: &'static str,
    },
    /// Like `Months`, but these columns are emptied and the row stays.
    Clear {
        category: Category,
        since: &'static str,
        only: &'static str,
        set: &'static str,
    },
    /// With the rows of another table.
    With(&'static str),
    /// Removed sooner by the job that is named.
    Sooner(&'static str),
}

/// A group of records with one period.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Category {
    Messages,
    Chat,
    Notifications,
    Reports,
    GameHistory,
    Rankings,
    Moderation,
    Security,
    Delivery,
    Analytics,
    Assistants,
    System,
    StaffAudit,
    PrivacyEvidence,
    Financial,
}

impl Category {
    pub const ALL: &'static [Category] = &[
        Self::Messages,
        Self::Chat,
        Self::Notifications,
        Self::Reports,
        Self::GameHistory,
        Self::Rankings,
        Self::Moderation,
        Self::Security,
        Self::Delivery,
        Self::Analytics,
        Self::Assistants,
        Self::System,
        Self::StaffAudit,
        Self::PrivacyEvidence,
        Self::Financial,
    ];

    pub const fn code(self) -> &'static str {
        match self {
            Self::Messages => "messages",
            Self::Chat => "chat",
            Self::Notifications => "notifications",
            Self::Reports => "reports",
            Self::GameHistory => "game_history",
            Self::Rankings => "rankings",
            Self::Moderation => "moderation",
            Self::Security => "security",
            Self::Delivery => "delivery",
            Self::Analytics => "analytics",
            Self::Assistants => "assistants",
            Self::System => "system",
            Self::StaffAudit => "staff_audit",
            Self::PrivacyEvidence => "privacy_evidence",
            Self::Financial => "financial",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|known| known.code() == code)
    }

    /// The setting is changed with the retention page. The others have a page
    /// of their own.
    pub const fn has_own_setting(self) -> bool {
        !matches!(
            self,
            Self::StaffAudit | Self::PrivacyEvidence | Self::Financial
        )
    }

    /// For the privacy page: the name, what it holds, why, and what the period
    /// counts from.
    pub const fn text(self) -> CategoryText {
        let (title, what, why, counts_from) = match self {
            Self::Messages => (
                "Messages",
                "Messages between players and alliance circulars.",
                "So that you and the other person can read them.",
                "sending",
            ),
            Self::Chat => (
                "Chat",
                "Lines in the public, universe and alliance chat.",
                "So that the channel can be read and abuse can be reported.",
                "sending",
            ),
            Self::Notifications => (
                "Notifications",
                "What the game told you.",
                "So that you can look up what happened while you were away.",
                "the notification",
            ),
            Self::Reports => (
                "Battle and espionage reports",
                "Battles, espionage and missile attacks that you took part in.",
                "So that everyone who took part can read the result.",
                "the event",
            ),
            Self::GameHistory => (
                "Game history",
                "Finished fleets, orders, trades, joint attacks and alliance records.",
                "So that you, your alliance and support can see what happened.",
                "the end of each",
            ),
            Self::Rankings => (
                "Ranking history",
                "Your daily points and places.",
                "To show how you and others develop.",
                "the day",
            ),
            Self::Moderation => (
                "Reports, bans and checks against cheating",
                "Reports by and about you, bans, appeals and findings.",
                "To enforce the rules and to let you appeal.",
                "closing the case or the end of the ban",
            ),
            Self::Security => (
                "Sign-ins and security",
                "Sessions, codes and security events, with network addresses in \
                 shortened or hashed form.",
                "To protect your account.",
                "the end of the session or the event",
            ),
            Self::Delivery => (
                "Email and SMS delivery",
                "That a message was sent to you and whether it arrived, not what it said.",
                "To deliver messages and to find faults.",
                "sending",
            ),
            Self::Analytics => (
                "Usage statistics",
                "Which pages and features are used, under a random number and only with \
                 your consent.",
                "To improve the game.",
                "the event",
            ),
            Self::Assistants => (
                "Use by assistants (MCP)",
                "What programs did with the access you gave them.",
                "So that you can check them.",
                "the call",
            ),
            Self::System => (
                "Technical records",
                "Faults and records of old functions.",
                "To run the service.",
                "the event",
            ),
            Self::StaffAudit => (
                "Actions of the staff",
                "Which member of staff did what, also to your account.",
                "To be able to check the staff.",
                "the action",
            ),
            Self::PrivacyEvidence => (
                "Privacy requests",
                "Your requests, consents and what was done about them.",
                "To prove that your rights were respected.",
                "closing the request, or the change of a consent",
            ),
            Self::Financial => (
                "Payments and Dark Matter",
                "Orders, refunds, purchases and changes of your Dark Matter.",
                "Because of accounting and tax law, and for refunds.",
                "the end of the order or the entry",
            ),
        };
        CategoryText {
            title,
            what,
            why,
            counts_from,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CategoryText {
    pub title: &'static str,
    pub what: &'static str,
    pub why: &'static str,
    pub counts_from: &'static str,
}

#[derive(Debug, Clone, Copy)]
pub struct DataTable {
    pub name: &'static str,
    /// Columns with the number of the person that a row belongs to or describes.
    pub people: &'static [&'static str],
    /// Columns with the number of someone who handled it.
    pub staff: &'static [&'static str],
    /// What a person wrote, their names, addresses and devices.
    pub personal: &'static [&'static str],
    /// Looked at, and cannot describe a person: codes, keys and numbers of
    /// things, or texts of the operator.
    pub codes: &'static [&'static str],
    pub export: Export,
    pub erase: &'static [Erase],
    pub keep: Keep,
    /// Which accounts a row belongs to when that is not a column: a subquery of
    /// account numbers, for legal holds.
    pub held: &'static str,
    pub why: &'static str,
}

impl DataTable {
    pub fn is_personal(&self) -> bool {
        !self.people.is_empty() || !self.personal.is_empty() || !self.held.is_empty()
    }

    const fn people(mut self, columns: &'static [&'static str]) -> Self {
        self.people = columns;
        self
    }
    const fn staff(mut self, columns: &'static [&'static str]) -> Self {
        self.staff = columns;
        self
    }
    const fn personal(mut self, columns: &'static [&'static str]) -> Self {
        self.personal = columns;
        self
    }
    const fn codes(mut self, columns: &'static [&'static str]) -> Self {
        self.codes = columns;
        self
    }
    const fn rows(
        mut self,
        section: &'static str,
        own: &'static str,
        without: &'static [&'static str],
    ) -> Self {
        self.export = Export::Rows {
            section,
            own,
            without,
        };
        self
    }
    const fn query(mut self, section: &'static str, sql: &'static str) -> Self {
        self.export = Export::Query { section, sql };
        self
    }
    const fn not_exported(mut self, reason: &'static str) -> Self {
        self.export = Export::Nothing(reason);
        self
    }
    const fn erase(mut self, steps: &'static [Erase]) -> Self {
        self.erase = steps;
        self
    }
    const fn account(mut self) -> Self {
        self.keep = Keep::Account;
        self
    }
    const fn months(self, category: Category, since: &'static str) -> Self {
        self.months_if(category, since, "TRUE")
    }
    const fn months_if(
        mut self,
        category: Category,
        since: &'static str,
        only: &'static str,
    ) -> Self {
        self.keep = Keep::Months {
            category,
            since,
            only,
        };
        self
    }
    const fn clear(
        mut self,
        category: Category,
        since: &'static str,
        only: &'static str,
        set: &'static str,
    ) -> Self {
        self.keep = Keep::Clear {
            category,
            since,
            only,
            set,
        };
        self
    }
    const fn keep_with(mut self, table: &'static str) -> Self {
        self.keep = Keep::With(table);
        self
    }
    const fn sooner(mut self, job: &'static str) -> Self {
        self.keep = Keep::Sooner(job);
        self
    }
    const fn held(mut self, accounts: &'static str) -> Self {
        self.held = accounts;
        self
    }
}

const fn table(name: &'static str, why: &'static str) -> DataTable {
    DataTable {
        name,
        people: &[],
        staff: &[],
        personal: &[],
        codes: &[],
        export: Export::Nothing("It holds nothing about a person."),
        erase: &[],
        keep: Keep::Always,
        held: "",
        why,
    }
}

/// `$1` alone lets PostgreSQL guess the type from the place it is used in.
fn typed(sql: &str) -> String {
    sql.replace(SUBJECT, "$1::INTEGER")
}

impl DataTable {
    /// One JSONB column with a row for each record in the export.
    pub fn export_sql(&self) -> Option<(&'static str, String)> {
        match self.export {
            Export::Rows {
                section,
                own,
                without,
            } => {
                let hidden: Vec<String> = without.iter().map(|name| format!("'{name}'")).collect();
                Some((
                    section,
                    typed(&format!(
                        "SELECT to_jsonb(row_of) - ARRAY[{}]::TEXT[] FROM {} AS row_of
                         WHERE {own} ORDER BY to_jsonb(row_of) -> 'id'",
                        hidden.join(", "),
                        self.name
                    )),
                ))
            }
            Export::Query { section, sql } => Some((section, typed(sql))),
            Export::Nothing(_) => None,
        }
    }

    /// The statements of an erasure, in order.
    pub fn erase_sql(&self) -> Vec<String> {
        self.erase
            .iter()
            .filter_map(|step| match step {
                Erase::Delete(own) => {
                    Some(typed(&format!("DELETE FROM {} WHERE {own}", self.name)))
                }
                Erase::Change(set, own) => Some(typed(&format!(
                    "UPDATE {} SET {set} WHERE {own}",
                    self.name
                ))),
                Erase::With(_) | Erase::BuiltIn(_) | Erase::Kept(_) => None,
            })
            .collect()
    }

    /// Condition for "a legal hold keeps this row", for a row called `row_of`.
    fn held_sql(&self) -> String {
        let accounts = if self.held.is_empty() {
            self.people
                .iter()
                .map(|column| format!("row_of.{column}"))
                .collect::<Vec<_>>()
                .join(", ")
        } else {
            self.held.to_string()
        };
        if accounts.is_empty() {
            return "FALSE".to_string();
        }
        format!(
            "EXISTS (SELECT 1 FROM privacy_held_accounts AS held WHERE held.user_id IN ({accounts}))"
        )
    }

    /// What the daily deletion does with the table, if anything.
    pub fn retention_rule(&self) -> Option<RetentionRule> {
        let (category, since, only, set) = match self.keep {
            Keep::Months {
                category,
                since,
                only,
            } => (category, since, only, None),
            Keep::Clear {
                category,
                since,
                only,
                set,
            } => (category, since, only, Some(set)),
            _ => return None,
        };
        let cutoff = match (category, since) {
            // The date itself was fixed when the request was closed.
            (Category::PrivacyEvidence, "retention_until") => "now()".to_string(),
            (Category::PrivacyEvidence, _) => {
                "now() - make_interval(months => privacy_evidence_retention_months(row_of.universe_id))"
                    .to_string()
            }
            _ => format!("retention_cutoff('{}')", category.code()),
        };
        Some(RetentionRule {
            table: self.name,
            category,
            since,
            due: format!("{since} < {cutoff} AND ({only})"),
            held: self.held_sql(),
            set,
        })
    }
}

/// How old rows of one table are found and removed.
#[derive(Debug, Clone)]
pub struct RetentionRule {
    pub table: &'static str,
    pub category: Category,
    since: &'static str,
    due: String,
    held: String,
    set: Option<&'static str>,
}

impl RetentionRule {
    /// Two counts: rows that would go, and rows that a legal hold keeps.
    pub fn count_sql(&self) -> String {
        format!(
            "SELECT count(*) FILTER (WHERE NOT held), count(*) FILTER (WHERE held)
             FROM (SELECT {} AS held FROM {} AS row_of WHERE {}) AS due",
            self.held, self.table, self.due
        )
    }

    /// The oldest `$1` rows that go. Rows that someone else is working with wait
    /// for the next batch, and nobody waits for this one.
    pub(super) fn batch_sql(&self, column: &str) -> String {
        format!(
            "SELECT {column} FROM {} AS row_of WHERE {} AND NOT {}
             ORDER BY {} LIMIT $1{}",
            self.table,
            self.due,
            self.held,
            self.since,
            // Nobody may change that log, so nobody can be working with a row,
            // and the service lacks the right to lock one.
            if self.table == "staff_audit_log" {
                ""
            } else {
                " FOR UPDATE OF row_of SKIP LOCKED"
            }
        )
    }

    /// The rows stay and lose only what describes a person.
    pub fn clears(&self) -> bool {
        self.set.is_some()
    }

    /// Removes one batch of at most `$1` rows, or clears it.
    pub fn remove_sql(&self) -> String {
        match self.set {
            None => format!(
                "DELETE FROM {} WHERE ctid = ANY (ARRAY({}))",
                self.table,
                self.batch_sql("row_of.ctid")
            ),
            Some(set) => format!(
                "UPDATE {} SET {set} WHERE ctid = ANY (ARRAY({}))",
                self.table,
                self.batch_sql("row_of.ctid")
            ),
        }
    }
}

/// The rules in the order in which they run.
pub fn retention_rules() -> impl Iterator<Item = RetentionRule> {
    DATA_INVENTORY.iter().filter_map(DataTable::retention_rule)
}

const MINE: &str = "user_id = $1";
pub(super) const NOT_IN_USE: &str = "A table of an older version. Nothing writes to it.";
const STAFF_ONLY: &str = "It says which member of staff did something.";
const OTHER_SIDE: &str =
    "It is also the record of the other side, which names accounts by number only.";
const EVIDENCE: &str =
    "It proves that a request was carried out. It names no one after the erasure.";

pub fn data_table(name: &str) -> Option<&'static DataTable> {
    DATA_INVENTORY.iter().find(|table| table.name == name)
}

include!("inventory_tables.rs");
