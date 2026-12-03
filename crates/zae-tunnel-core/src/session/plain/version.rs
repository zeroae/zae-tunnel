//! What a version says that an end does, as AWS's other end reads it.

use std::cmp::Ordering;

/// Whether a client multiplexes, as AWS's agent reads its version.
pub(super) fn client_multiplexes(version: &str) -> bool {
    compare(version, "1.1.70") != Ordering::Less
}

/// Whether an agent multiplexes, as AWS's client reads its version.
pub(super) fn agent_multiplexes(version: &str) -> bool {
    is_after(version, "3.0.196.0")
}

/// Whether a client that multiplexes keeps its smux alive, as AWS's agent reads its
/// version. Later ones do not, because it keeps the session from being idle.
pub(super) fn client_keeps_alive(version: &str) -> bool {
    compare(version, "1.2.331.0") != Ordering::Greater
}

/// Whether an agent that multiplexes keeps its smux alive, as AWS's client reads
/// its version.
pub(super) fn agent_keeps_alive(version: &str) -> bool {
    !is_after(version, "3.1.1511.0")
}

/// How AWS's agent compares two versions: a part that is no number is compared as
/// text. Its rule for a pre-release in three parts is not here: AWS releases none.
fn compare(version: &str, other: &str) -> Ordering {
    let parts = version.split('.').zip(other.split('.'));
    let mut orders = parts.map(
        |(part, other)| match (part.parse::<i64>(), other.parse::<i64>()) {
            (Ok(part), Ok(other)) => part.cmp(&other),
            _ => part.cmp(other),
        },
    );
    let length = |version: &str| version.split('.').count();
    let differs = orders.find(|order| *order != Ordering::Equal);
    differs.unwrap_or_else(|| length(version).cmp(&length(other)))
}

/// How AWS's client reads that a version is after another: one of another length,
/// or with a part that is no number as far as it has to be read, is not.
fn is_after(version: &str, other: &str) -> bool {
    if version.split('.').count() != other.split('.').count() {
        return false;
    }
    for (part, other) in version.split('.').zip(other.split('.')) {
        match (part.parse::<i64>(), other.parse::<i64>()) {
            (Ok(part), Ok(other)) if part != other => return part > other,
            (Ok(_), Ok(_)) => {}
            _ => return false,
        }
    }
    false
}
