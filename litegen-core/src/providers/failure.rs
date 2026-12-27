//! Work that came to nothing, and whose word that is.
//!
//! A vendor bills what it made, whether or not anybody got it, and only it
//! knows whether it made anything. So a failure says whose word it is. The
//! vendor's own, that it made nothing: it turned the work away, says that the
//! work failed, or let go of a job before that ran. Anything else leaves the
//! question open: an answer that never came or can't be read, a state litegen
//! doesn't know, a result it can't fetch, read or keep, or one that its vendor
//! withheld. The vendor's documents go before that, and each adapter quotes
//! them: a failure that they bill, or may, leaves the question open too, and
//! what they don't bill came to nothing.
//!
//! Nobody is charged for what they didn't get, either way. What this decides is
//! whether the price counts against what the gateway's operator, who pays the
//! vendor, lets an org use.

/// What a vendor made of work that nobody has a result of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Made {
    /// Nothing, by its own word, or nothing that it bills.
    Nothing,
    /// Nobody says that it made nothing: it may have made it, and bills it.
    #[default]
    Maybe,
}

/// Why a job has nothing to show, and what its vendor made of it.
///
/// Words alone (`"…".into()`) are nobody's word that the vendor made nothing:
/// an adapter that has read the vendor's says so ([`Failure::by_vendor`]). A
/// failure reads as its words.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Failure {
    why: String,
    made: Made,
}

impl Failure {
    pub fn new(why: impl Into<String>, made: Made) -> Self {
        Self { why: why.into(), made }
    }

    /// By the vendor's own word the job came to nothing that it bills, and `why`.
    pub fn by_vendor(why: impl Into<String>) -> Self {
        Self::new(why, Made::Nothing)
    }

    pub fn made(&self) -> Made {
        self.made
    }
}

impl From<String> for Failure {
    fn from(why: String) -> Self {
        Self::new(why, Made::Maybe)
    }
}

impl From<&str> for Failure {
    fn from(why: &str) -> Self {
        why.to_string().into()
    }
}

impl From<Failure> for String {
    fn from(failure: Failure) -> Self {
        failure.why
    }
}

impl std::ops::Deref for Failure {
    type Target = str;

    fn deref(&self) -> &str {
        &self.why
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.why)
    }
}
