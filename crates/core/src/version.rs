//! Telling a newer version from an older one.

/// `v1.2.3` as numbers. `None` for anything else, trial versions like `1.2.3-beta` included.
fn numbers(version: &str) -> Option<[u64; 3]> {
    let version = version.trim();
    let mut parts = version.strip_prefix(['v', 'V']).unwrap_or(version).split('.');
    let mut next = |needed: bool| match parts.next() {
        Some(part) if part.bytes().all(|b| b.is_ascii_digit()) => part.parse().ok(),
        None if !needed => Some(0),
        _ => None,
    };
    let all = [next(true)?, next(false)?, next(false)?];
    parts.next().is_none().then_some(all)
}

/// Whether `offered` is a later version than `own`.
pub fn is_newer(offered: &str, own: &str) -> bool {
    matches!((numbers(offered), numbers(own)), (Some(offered), Some(own)) if offered > own)
}

#[cfg(test)]
mod tests {
    use super::is_newer;

    #[test]
    fn compares_numbers_not_letters() {
        assert!(is_newer("v0.10.0", "0.9.9") && is_newer("1.0", "0.9.9") && is_newer("0.7.1", "0.7.0"));
        assert!(!is_newer("0.7.0", "0.7.0") && !is_newer("v0.6.9", "0.7.0"));
        assert!(!is_newer("0.8.0-beta", "0.7.0") && !is_newer("latest", "0.7.0") && !is_newer("", "0.7.0") && !is_newer("1.2.3.4", "0.7.0"));
    }
}
