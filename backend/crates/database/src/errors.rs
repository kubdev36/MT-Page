//! Classify database errors: transient (retry may succeed) vs permanent (retrying is pointless).

/// SQLSTATE codes worth retrying: serialization failure, deadlock, admin shutdown,
/// cannot connect now, too many connections, and the whole connection-exception class (08xxx).
const TRANSIENT_CODES: &[&str] = &["40001", "40P01", "57P01", "57P03", "53300"];

pub fn is_transient(err: &sqlx::Error) -> bool {
    match err {
        sqlx::Error::Io(_)
        | sqlx::Error::PoolTimedOut
        | sqlx::Error::PoolClosed
        | sqlx::Error::WorkerCrashed
        | sqlx::Error::Protocol(_) => true,
        sqlx::Error::Database(db) => db
            .code()
            .is_some_and(|c| c.starts_with("08") || TRANSIENT_CODES.contains(&c.as_ref())),
        _ => false,
    }
}

/// SQLSTATE of a database error, if any (for logs).
pub fn sqlstate(err: &sqlx::Error) -> Option<String> {
    match err {
        sqlx::Error::Database(db) => db.code().map(|c| c.to_string()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pool_timeout_is_transient() {
        assert!(is_transient(&sqlx::Error::PoolTimedOut));
        assert!(!is_transient(&sqlx::Error::RowNotFound));
    }
}
