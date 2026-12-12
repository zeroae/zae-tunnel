use semver::Version;

/// What the core's `upstream/aws-agent/version.txt` pins, which a build reads.
const PINNED: &str = zae_tunnel_core::AWS_AGENT_VERSION;

/// The version that the agent reports, in the numbering of AWS's agent: the version of
/// AWS's agent that this one was last checked against. AWS's service takes no port
/// forwarding to a version that it considers too old.
pub const AGENT_VERSION: &str = {
    assert!(
        is_version(PINNED.as_bytes()),
        "the core's upstream/aws-agent/version.txt holds four numbers with dots between them"
    );
    PINNED
};

/// The name that the agent reports, which is its own.
pub const AGENT_NAME: &str = "zae-tunnel-agent";

/// The agent's own version, which is the one of the zae-tunnel it is in.
pub(crate) const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The version that is needed, where a broker accepts none below `lowest` and this one
/// is. What is no version asks for nothing.
pub(crate) fn needed(lowest: &str) -> Option<String> {
    needed_by(VERSION, lowest)
}

/// The same for an agent of the version `own`.
fn needed_by(own: &str, lowest: &str) -> Option<String> {
    let lowest = Version::parse(lowest).ok()?;
    let own = Version::parse(own).expect("a package has a version");
    (own < lowest).then(|| lowest.to_string())
}

/// Whether this is four numbers with dots between them.
const fn is_version(text: &[u8]) -> bool {
    let (mut at, mut digits, mut dots) = (0, 0, 0);
    while at < text.len() {
        match text[at] {
            b'0'..=b'9' => digits += 1,
            b'.' if digits > 0 => {
                dots += 1;
                digits = 0;
            }
            _ => return false,
        }
        at += 1;
    }
    dots == 3 && digits > 0
}

#[cfg(test)]
mod tests {
    use semver::Version;

    use super::needed_by;

    /// The construct's default lowest agent version at an issuer outside the deployment,
    /// `OUTSIDE_ISSUER_AGENT_VERSION` in `packages/zae-tunnel-cdk/src/broker.ts`.
    fn outside_issuer_floor() -> &'static str {
        let construct = include_str!("../../../packages/zae-tunnel-cdk/src/broker.ts");
        construct
            .lines()
            .find_map(|line| {
                line.strip_prefix("const OUTSIDE_ISSUER_AGENT_VERSION = \"")?
                    .strip_suffix("\";")
            })
            .expect("the construct declares OUTSIDE_ISSUER_AGENT_VERSION")
    }

    // Every release after the first that reads the standard path keeps the construct's
    // floor at an outside issuer (#389), so the agent of each is told nothing there.
    #[test]
    fn a_release_after_the_floor_of_an_outside_issuer_is_told_nothing() {
        let floor = outside_issuer_floor();
        let first = Version::parse(floor).unwrap();
        let (major, minor, patch) = (first.major, first.minor, first.patch);
        for later in [
            format!("{major}.{minor}.{}", patch + 1),
            format!("{major}.{}.0", minor + 1),
            format!("{}.0.0", major + 1),
        ] {
            assert_eq!(needed_by(&later, floor), None, "{later}");
        }
        assert_eq!(needed_by(floor, floor), None);
    }

    // The released agent before it, 0.1.1, the newest release whose agent does not read
    // the standard path (`zae-tunnel-agent-0-1` in `crates/zae-tunnel/Cargo.toml`), and a
    // pre-release of it, which Semantic Versioning puts below the release, and which the
    // release's check refuses to publish (`scripts/ci/release-agent-floor.mjs`): each is
    // told the floor.
    #[test]
    fn an_agent_before_the_floor_of_an_outside_issuer_is_told_it() {
        let floor = outside_issuer_floor();
        for older in ["0.1.1".to_owned(), format!("{floor}-rc.1")] {
            assert_eq!(needed_by(&older, floor), Some(floor.to_owned()), "{older}");
        }
    }
}
