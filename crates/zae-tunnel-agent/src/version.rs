use semver::Version;

/// What `upstream/aws-agent/version.txt` pins, which a build reads.
const PINNED: &str = include_str!("../../../upstream/aws-agent/version.txt").trim_ascii();

/// The version that the agent reports, in the numbering of AWS's agent: the version of
/// AWS's agent that this one was last checked against. AWS's service takes no port
/// forwarding to a version that it considers too old.
pub const AGENT_VERSION: &str = {
    assert!(
        is_version(PINNED.as_bytes()),
        "upstream/aws-agent/version.txt holds four numbers with dots between them"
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
    let lowest = Version::parse(lowest).ok()?;
    let own = Version::parse(VERSION).expect("a package has a version");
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
