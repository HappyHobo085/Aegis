// Design notes: src-tauri/DESIGN-NOTES.md § src/adblock_lists.rs
pub const EASYLIST: &str = include_str!("../resources/easylist.txt");
pub const EASYPRIVACY: &str = include_str!("../resources/easyprivacy.txt");
pub const PETER_LOWE: &str = include_str!("../resources/peter-lowe.txt");
pub const ABUSE_TLDS: &str = include_str!("../resources/abuse-tlds.txt");

pub const ALL: [&str; 4] = [EASYLIST, EASYPRIVACY, PETER_LOWE, ABUSE_TLDS];

#[cfg(test)]
const LARGE_LISTS: [&str; 3] = [EASYLIST, EASYPRIVACY, PETER_LOWE];

#[cfg(test)]
mod tests {
    use super::{ABUSE_TLDS, EASYLIST, EASYPRIVACY, LARGE_LISTS};

    #[test]
    fn bundles_easylist_and_easyprivacy_and_peter_lowe() {
        for (i, list) in LARGE_LISTS.iter().enumerate() {
            assert!(
                list.len() > 10_000,
                "bundled list {i} looks too small: {} bytes",
                list.len()
            );
        }
        assert!(EASYLIST.contains("doubleclick.net"));
        assert!(EASYPRIVACY.contains("google-analytics.com"));
        assert!(
            !EASYLIST.contains("google-analytics.com"),
            "EasyList shouldn't carry analytics — that's EasyPrivacy's job"
        );
        assert!(
            ABUSE_TLDS.contains("||cfd^"),
            "abuse-TLD list must block .cfd"
        );
    }
}
