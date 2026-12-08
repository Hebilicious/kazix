//! Domain refusal outcomes distinguishing readable-state failures from policy refusals.

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusable<T> {
    Done(T),
    NotesUnreadable(Vec<String>),
    ReleasesUnreadable(Vec<String>),
    Refused(Vec<String>),
}

impl<T> Refusable<T> {
    pub fn into_result(self) -> Result<T, Vec<String>> {
        match self {
            Self::Done(value) => Ok(value),
            Self::NotesUnreadable(problems)
            | Self::ReleasesUnreadable(problems)
            | Self::Refused(problems) => Err(problems),
        }
    }
}
