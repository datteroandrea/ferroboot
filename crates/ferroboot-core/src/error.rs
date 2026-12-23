use std::fmt;

/// An error that explains why the application could not start and what to do about it,
/// in the spirit of Spring Boot's failure analyzers.
///
/// [`App::run`](crate::App::run) prints it as a report instead of a bare error chain.
#[derive(Debug, Clone)]
pub struct StartupError {
    pub description: String,
    pub action: String,
}

impl StartupError {
    pub fn new(description: impl Into<String>, action: impl Into<String>) -> Self {
        Self { description: description.into(), action: action.into() }
    }

    /// Formats the report printed on startup failure.
    pub fn report(&self) -> String {
        format!(
            "\n***************************\nAPPLICATION FAILED TO START\n***************************\n\n\
             Description:\n\n    {}\n\nAction:\n\n    {}\n",
            self.description, self.action
        )
    }
}

impl fmt::Display for StartupError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.description)
    }
}

impl std::error::Error for StartupError {}
