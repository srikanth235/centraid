use centraid_api_proto::core_v1::Hello;

pub const SCHEMA_VERSION: u32 = 1;

pub const MIN_SUPPORTED: u32 = 1;

pub const WINDOW_MINORS: u32 = 3;

pub fn local_hello(product_version: &str, capabilities: &[&str]) -> Hello {
    Hello {
        schema_version: SCHEMA_VERSION,
        min_supported: MIN_SUPPORTED,
        product_version: product_version.to_owned(),
        capabilities: capabilities.iter().map(|name| (*name).to_owned()).collect(),
        identity: None,
    }
}

pub fn missing_capabilities<'a>(local: &Hello, required: &'a [&'a str]) -> Vec<&'a str> {
    required
        .iter()
        .copied()
        .filter(|name| !local.capabilities.iter().any(|held| held == name))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_required_capability_this_build_lacks_is_reported() {
        let local = local_hello("1.0.0", &["replica", "commands"]);
        assert!(missing_capabilities(&local, &["replica"]).is_empty());
        assert_eq!(
            missing_capabilities(&local, &["replica", "media", "search"]),
            ["media", "search"]
        );
    }

    #[test]
    fn this_build_admits_itself() {
        let mine = local_hello("1.0.0-alpha.0", &[]);
        assert!(mine.min_supported <= mine.schema_version);
        const {
            assert!(
                MIN_SUPPORTED <= SCHEMA_VERSION,
                "a floor above the version this build speaks admits nobody, itself included"
            );
        }
        assert_eq!(WINDOW_MINORS, 3, "open question 4's ruling");
    }
}
