use super::*;

/// `putrequest`'s defaults give way to the request's own headers of their
/// names, in any case (`skip_host`, `skip_accept_encoding`); the others
/// keep their place.
#[test]
fn a_request_s_own_host_or_accept_encoding_replaces_the_default() {
    let names = |own: &[(&str, &str)]| {
        let own = Headers::from_pairs(own.iter().copied());
        wire_headers("h.example", &own)
            .into_iter()
            .map(|(name, value)| format!("{name}: {value}"))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        names(&[("User-Agent", "u")]),
        [
            "Host: h.example",
            "Accept-Encoding: identity",
            "User-Agent: u"
        ]
    );
    assert_eq!(
        names(&[("accept-encoding", "gzip"), ("User-Agent", "u")]),
        ["Host: h.example", "accept-encoding: gzip", "User-Agent: u"]
    );
    assert_eq!(
        names(&[("User-Agent", "u"), ("HOST", "other.example")]),
        [
            "Accept-Encoding: identity",
            "User-Agent: u",
            "HOST: other.example"
        ]
    );
}
