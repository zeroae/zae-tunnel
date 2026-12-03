//! The multiplexing of a plain session is not for a session with the tunnel layer,
//! whatever the session's document and the versions of its ends say. The type of a
//! session with the tunnel layer, `Session`, cannot name smux: `smux` is a private
//! module of `session::plain`.

mod two_cores;

use two_cores::{
    End,
    tunnel::{Core, TwoTunnels, agent_role, client_role},
};
use zae_tunnel_core::tunnel::{Event, Role, Settings};

/// What an end sent of its stream after the handshake of the session.
fn carried(cores: &TwoTunnels, by: End) -> Vec<u8> {
    let sent = cores.sent.iter().filter(|(end, _)| *end == by);
    let sent = sent.map(|(_, message)| two_cores::read(message));
    let carried = sent.filter(|message| message.payload_type == 1);
    carried.flat_map(|message| message.payload).collect()
}

/// Whether bytes are messages of the tunnel layer's channel and nothing else: each
/// has its length before it, in two bytes.
fn is_channel(mut bytes: &[u8]) -> bool {
    while let [high, low, rest @ ..] = bytes {
        let length = u16::from_be_bytes([*high, *low]).into();
        // A message has at least a tag of 16 bytes.
        let Some(rest) = rest.get(length..).filter(|_| length >= 16) else {
            return false;
        };
        bytes = rest;
    }
    bytes.is_empty()
}

#[test]
fn a_session_with_the_tunnel_layer_is_not_multiplexed_with_smux() {
    let mut role = agent_role();
    let Role::Agent { properties, .. } = &mut role else {
        unreachable!()
    };
    // With these, a plain session is.
    properties.insert("type".into(), "LocalPortForwarding".into());
    let mut cores = TwoTunnels::new(Settings::default());
    cores.agent = Core::new(role, Settings::default(), two_cores::random(2));
    cores.client = Core::new(client_role(), Settings::default(), two_cores::random(1));

    cores.grant();
    cores.connect();
    cores.run();

    for end in [End::Client, End::Agent] {
        let events = &cores.core(end).events;
        assert!(matches!(events[..], [Event::Open { .. }]), "{events:?}");
        let carried = carried(&cores, end);
        assert!(!carried.is_empty() && is_channel(&carried));
    }
    let open = [1, 0, 0, 0, 3, 0, 0, 0];
    assert!(!is_channel(&open));
}
