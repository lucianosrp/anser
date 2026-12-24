//! When a sync runs: the plain decisions behind lib.rs.

/// What was asked for while a sync ran.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Asked {
    pub sync: bool,
    pub live: bool,
}

/// What runs when a sync ends.
#[derive(Debug, PartialEq)]
pub enum Next {
    Nothing,
    Sync,
    Live,
}

/// One more run, however often it was asked for. A live refresh ends with a
/// sync of its own, so it answers both. Signed out, neither runs: signing in
/// syncs.
pub fn next(asked: Asked, signed_out: bool) -> Next {
    match asked {
        _ if signed_out => Next::Nothing,
        Asked { live: true, .. } => Next::Live,
        Asked { sync: true, .. } => Next::Sync,
        _ => Next::Nothing,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_more_run_follows_what_was_asked_for() {
        let asked = |sync, live| Asked { sync, live };
        assert_eq!(next(asked(false, false), false), Next::Nothing);
        assert_eq!(next(asked(true, false), false), Next::Sync);
        assert_eq!(next(asked(false, true), false), Next::Live);
        assert_eq!(next(asked(true, true), false), Next::Live);
        assert_eq!(next(asked(true, true), true), Next::Nothing);
    }
}
