//! Ferrocull binary entry point: installs tracing and starts the UI.

fn main() -> ferrocull_ui::Result {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::from_default_env()
                .add_directive("ferrocull=debug".parse().expect("valid directive")),
        )
        .init();

    ferrocull_ui::run()
}

#[cfg(test)]
mod tests {
    const INFO_PLIST: &str = include_str!("../../../assets/macos/Info.plist");

    fn plist_string(key: &str) -> Option<&'static str> {
        INFO_PLIST
            .split_once(&format!("<key>{key}</key>"))
            .and_then(|(_, rest)| rest.trim_start().strip_prefix("<string>"))
            .and_then(|rest| rest.split_once("</string>"))
            .map(|(value, _)| value)
    }

    /// Apple accepts only digits and periods in a bundle version, so a
    /// pre-release suffix on the workspace version is left out.
    #[test]
    fn macos_bundle_version_matches_the_workspace() {
        let workspace = concat!(
            env!("CARGO_PKG_VERSION_MAJOR"),
            ".",
            env!("CARGO_PKG_VERSION_MINOR"),
            ".",
            env!("CARGO_PKG_VERSION_PATCH"),
        );

        for key in ["CFBundleShortVersionString", "CFBundleVersion"] {
            assert_eq!(plist_string(key), Some(workspace), "{key} in Info.plist");
        }
    }
}
