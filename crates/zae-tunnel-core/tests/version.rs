//! The core carries the version the workspace declares.

#[test]
fn the_core_is_the_version_the_workspace_declares() {
    let workspace = include_str!("../../../Cargo.toml");
    let declared = workspace
        .lines()
        .find_map(|line| line.strip_prefix("version = "))
        .expect("the workspace declares a version")
        .trim_matches('"');

    assert_eq!(zae_tunnel_core::VERSION, declared);
}
