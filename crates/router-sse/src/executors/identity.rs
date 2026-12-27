//! Auth identity headers that an upstream gates on.

/// The `kilocodeOrg` hook: only when `providerSpecificData.orgId` is set.
pub fn kilocode_org_header(org_id: Option<&str>) -> Option<(&'static str, String)> {
    let org_id = org_id.filter(|s| !s.is_empty())?;
    Some(("X-Kilocode-OrganizationID", org_id.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kilocode_org_header_is_omitted_without_an_org() {
        assert!(kilocode_org_header(None).is_none());
        assert!(kilocode_org_header(Some("")).is_none());
        assert_eq!(
            kilocode_org_header(Some("o1")),
            Some(("X-Kilocode-OrganizationID", "o1".to_string()))
        );
    }
}
