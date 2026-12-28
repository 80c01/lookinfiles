//! ssh_target: the host, user, port and key of a machine.

use crate::support::Suite;
use lookin::core::ssh_target::SshTarget;

pub const SUITE: Suite =
    Suite { name: "ssh_target", cases: &[("full", full), ("not_set", not_set), ("options", options)], ..Suite::BASE };

fn full() {
    let t = SshTarget::new(b"srv", Some(b"me"), 2222, Some(b"~/.ssh/k"));
    assert_eq!((t.host(), t.user(), t.port()), (&b"srv"[..], &b"me"[..], 2222));
    assert_eq!(t.user_c(), Some(c"me"));
    assert_eq!(t.identity_file(), Some(c"~/.ssh/k"));
    assert_eq!(t.real_port(), 2222);
    assert_eq!(t.destination(), b"me@srv");
    assert_eq!(t.clone(), t);
    assert_ne!(t, SshTarget::new(b"srv", Some(b"me"), 22, Some(b"~/.ssh/k")));
}

/// A host or a user that ssh would read as an option: no host
fn options() {
    for (host, user) in [(&b"-oProxyCommand=x"[..], None), (b"srv", Some(&b"-oProxyCommand=x"[..]))] {
        assert_eq!(SshTarget::new(host, user, 0, None).destination(), b"");
    }
}

/// Empty is not set
fn not_set() {
    for none in [None, Some(&b""[..])] {
        let t = SshTarget::new(b"srv", none, 0, none);
        assert_eq!(t.user_c(), None);
        assert_eq!(t.identity_file(), None);
        assert_eq!(t.real_port(), 22);
        assert_eq!(t.destination(), b"srv");
        assert_eq!(t, SshTarget::new(b"srv", None, 0, None));
    }
    assert_eq!(SshTarget::default().destination(), b"");
}
