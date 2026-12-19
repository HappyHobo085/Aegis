// Design notes: src-tauri/DESIGN-NOTES.md § src/adblock_convert.rs
use adblock::content_blocking::{CbAction, CbRule, CbTrigger, CbType};
use adblock::lists::{FilterSet, ParseOptions};

pub fn to_content_blocker_chunks(
    filter_lists: &[&str],
    max_per_chunk: usize,
    allowlist: &[String],
) -> Result<Vec<String>, String> {
    let mut set = FilterSet::new(true);
    for list in filter_lists {
        set.add_filter_list(list.to_string(), ParseOptions::default());
    }
    let (rules, _used) = set
        .into_content_blocking()
        .map_err(|_| "into_content_blocking failed".to_string())?;
    let exemptions = allowlist_exemptions(allowlist);
    let mut chunks = Vec::new();
    for chunk in rules.chunks(max_per_chunk.max(1)) {
        let mut owned = chunk.to_vec();
        owned.extend(exemptions.iter().cloned());
        chunks.push(serde_json::to_string(&owned).map_err(|e| e.to_string())?);
    }
    Ok(chunks)
}

fn allowlist_exemptions(allowlist: &[String]) -> Vec<CbRule> {
    let mut out = Vec::new();
    for host in allowlist {
        let Some(host) = usable_if_domain(host) else {
            continue;
        };
        out.push(CbRule {
            action: CbAction {
                typ: CbType::IgnorePreviousRules,
                selector: None,
            },
            trigger: CbTrigger {
                url_filter: ".*".to_string(),
                if_domain: Some(vec![format!("*{host}")]),
                ..CbTrigger::default()
            },
        });
    }
    out
}

fn usable_if_domain(host: &str) -> Option<String> {
    let h = host.trim().trim_start_matches('.').to_ascii_lowercase();
    if h.is_empty() {
        return None;
    }
    if !h
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
    {
        return None;
    }
    Some(h)
}

#[cfg(test)]
mod tests {
    use super::to_content_blocker_chunks;

    fn convert_one(list: &str) -> String {
        to_content_blocker_chunks(&[list], usize::MAX, &[])
            .unwrap()
            .into_iter()
            .next()
            .unwrap_or_else(|| "[]".to_string())
    }

    #[test]
    fn converts_a_network_rule_to_a_block_action() {
        let json = convert_one("||ads.example.com^");
        assert_ne!(json, "[]", "expected at least one rule");
        assert!(
            json.contains("ads.example.com") || json.contains("ads\\\\.example"),
            "json: {json}"
        );
        assert!(
            json.contains("\"block\""),
            "expected a block action: {json}"
        );
    }

    #[test]
    fn empty_input_yields_empty_array() {
        assert_eq!(convert_one(""), "[]");
    }

    #[test]
    fn bundled_lists_convert_and_cover_trackers() {
        let chunks = to_content_blocker_chunks(&crate::adblock_lists::ALL, 25_000, &[]).unwrap();
        assert!(
            !chunks.is_empty(),
            "bundled lists must convert to at least one chunk"
        );
        let all: String = chunks.concat();
        assert!(all.contains("doubleclick"), "EasyList ad rule must convert");
        assert!(
            all.contains("google-analytics"),
            "EasyPrivacy tracker rule must convert (Linux content-filter coverage)"
        );
    }

    #[test]
    fn chunks_respect_the_max_size() {
        let rules = (0..50)
            .map(|i| format!("||ads{i}.example.com^"))
            .collect::<Vec<_>>()
            .join("\n");
        let chunks = to_content_blocker_chunks(&[&rules], 10, &[]).unwrap();
        assert!(
            chunks.len() >= 5,
            "expected several chunks, got {}",
            chunks.len()
        );
        for c in &chunks {
            assert!(c.starts_with('[') && c.ends_with(']'));
        }
    }

    #[test]
    fn allowlisted_hosts_get_an_ignore_previous_rules_exception() {
        let chunks = to_content_blocker_chunks(
            &["||ads.example.com^"],
            usize::MAX,
            &["trusted.example".to_string()],
        )
        .unwrap();
        let all = chunks.concat();
        assert!(
            all.contains("if-domain") && all.contains("trusted.example"),
            "an ad-block-allowlisted host must be exempted from the declarative WebKit \
             filters by an ignore-previous-rules action scoped with if-domain, but no \
             such trigger was emitted. \
             (Note: a bare `ignore-previous-rules` is ALWAYS present from Brave's \
             first-party-document default, so asserting on that alone is vacuous.) \
             output: {all}"
        );
        assert!(
            all.contains("*trusted.example"),
            "the exemption must cover subdomains of an allowlisted host (star-prefixed \
             if-domain entry). output: {all}"
        );
        assert!(
            all.contains("ads\\\\.example\\\\.com"),
            "the block rule must still be present alongside the exemption. output: {all}"
        );
    }

    #[test]
    fn every_chunk_carries_the_exemption_not_just_the_last() {
        let rules = (0..50)
            .map(|i| format!("||ads{i}.example.com^"))
            .collect::<Vec<_>>()
            .join("\n");
        let chunks =
            to_content_blocker_chunks(&[&rules], 10, &["trusted.example".to_string()]).unwrap();
        assert!(
            chunks.len() >= 5,
            "expected the 50 rules split across several chunks, got {}",
            chunks.len()
        );
        for (i, c) in chunks.iter().enumerate() {
            assert!(
                c.contains("if-domain") && c.contains("trusted.example"),
                "chunk {i}/{} carries no exemption, so its block rules still apply to an \
                 allowlisted page (WebKit scopes ignore-previous-rules to one content \
                 filter). chunk: {c}",
                chunks.len()
            );
        }
        let baseline = to_content_blocker_chunks(&[&rules], 10, &[]).unwrap();
        assert_eq!(
            chunks.len(),
            baseline.len(),
            "the allowlist must not change how the rules are chunked"
        );
        for (i, (with, without)) in chunks.iter().zip(baseline.iter()).enumerate() {
            assert_eq!(
                with.contains("\"block\""),
                without.contains("\"block\""),
                "chunk {i} gained/lost block rules when the allowlist was added: {with}"
            );
        }
        assert!(
            baseline.iter().any(|c| c.contains("\"block\"")),
            "the baseline must actually block somewhere, or the test above is vacuous"
        );
    }

    #[test]
    fn exemptions_do_not_create_extra_chunks() {
        let rules = (0..50)
            .map(|i| format!("||ads{i}.example.com^"))
            .collect::<Vec<_>>()
            .join("\n");
        let without = to_content_blocker_chunks(&[&rules], 10, &[]).unwrap();
        let with = to_content_blocker_chunks(
            &[&rules],
            10,
            &["a.example".to_string(), "b.example".to_string()],
        )
        .unwrap();
        assert_eq!(
            with.len(),
            without.len(),
            "exemptions must ride along inside existing chunks, not append a chunk of \
             their own (a chunk holding no block rules cannot exempt anything)"
        );
    }

    #[test]
    fn unusable_allowlist_hosts_are_dropped_not_emitted() {
        for bad in [
            "",
            "  ",
            ".example.com",
            "ex ample.com",
            "example.com/ads",
            "exämple.com",
            "example.com:8080",
            "exa_mple.com",
        ] {
            let chunks =
                to_content_blocker_chunks(&["||ads.example.com^"], usize::MAX, &[bad.to_string()])
                    .unwrap();
            let all = chunks.concat();
            let usable = bad.trim().trim_start_matches('.').to_ascii_lowercase();
            let expect_emitted = !usable.is_empty()
                && usable
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.');
            assert_eq!(
                all.contains("if-domain"),
                expect_emitted,
                "host {bad:?} -> {all}"
            );
        }
    }
}
