//! Ferrocull binary entry point: installs tracing and starts the UI.

/// Have glibc give the memory of every large buffer back when it is freed.
///
/// It raises the size from which it does so each time such a buffer is freed, up to
/// 32 MB. From then on each thread keeps the pictures it decoded: checking the
/// sharpness of 286 photos left 1.8 GB in use, and under 200 MB with a fixed size.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[expect(unsafe_code, reason = "glibc has no other way to set it from inside")]
fn return_freed_memory() {
    const LARGE: libc::c_int = 1024 * 1024;
    // SAFETY: `mallopt` takes two integers and holds the locks of the allocator.
    let is_set = unsafe { libc::mallopt(libc::M_MMAP_THRESHOLD, LARGE) } == 1;
    if !is_set {
        tracing::warn!("the allocator keeps large buffers after they are freed");
    }
}

fn main() -> ferrocull_ui::Result {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::from_default_env()
                .add_directive("ferrocull=debug".parse().expect("valid directive")),
        )
        .init();

    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    return_freed_memory();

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
