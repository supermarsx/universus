//! What goes wrong is said in one plain sentence, with the next step to take.

/// Exit codes. They never change; scripts rely on them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    Failed = 1,
    Usage = 2,
    NotConfirmed = 3,
    NotSetUp = 4,
    NoEngine = 5,
    Busy = 6,
    Problems = 7,
    WentBack = 8,
    Interrupted = 130,
}

/// For the help and the documents.
pub const CODES: &[(i32, &str)] = &[
    (0, "done"),
    (1, "failed"),
    (2, "wrong use"),
    (3, "not confirmed"),
    (4, "not set up yet"),
    (5, "the engine is missing or does not answer"),
    (6, "another run is going on"),
    (7, "a check found problems"),
    (8, "the update failed, the version before runs again"),
    (130, "stopped with Ctrl+C"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub code: Code,
    pub message: String,
    pub next: Option<String>,
}

pub type Result<T> = std::result::Result<T, Failure>;

impl Failure {
    pub fn new(code: Code, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            next: None,
        }
    }

    pub fn next(mut self, step: impl Into<String>) -> Self {
        self.next = Some(step.into());
        self
    }
}

pub fn failed(message: impl Into<String>) -> Failure {
    Failure::new(Code::Failed, message)
}

pub fn usage(message: impl Into<String>) -> Failure {
    Failure::new(Code::Usage, message)
}

/// For files, with the name of what was tried.
pub fn at<T>(what: impl std::fmt::Display, result: std::io::Result<T>) -> Result<T> {
    result.map_err(|error| {
        let failure = failed(format!("{what}: {error}"));
        match error.kind() {
            std::io::ErrorKind::PermissionDenied => failure
                .next("Use the account that installed the game, or correct the owner of the file"),
            std::io::ErrorKind::StorageFull => {
                failure.next("Make room on the disk, then run the same command again")
            }
            _ => failure,
        }
    })
}
