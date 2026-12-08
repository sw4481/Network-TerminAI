//! Pure caller policy; native integration must supply trustworthy metadata, never IPC JSON.

#[derive(Clone, Copy)]
pub enum AssetOrigin {
    Tauri,
    Http,
    Https,
}

pub struct CallerPolicy {
    asset: AssetOrigin,
    development: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub struct CallerDenied;

impl std::fmt::Display for CallerDenied {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Firewall migration command is not available to this caller")
    }
}
impl std::error::Error for CallerDenied {}

impl CallerPolicy {
    pub const fn production(asset: AssetOrigin) -> Self {
        Self {
            asset,
            development: false,
        }
    }

    /// Only for native dev builds using the checked-in devUrl, never frontend settings.
    pub const fn native_development(asset: AssetOrigin) -> Self {
        Self {
            asset,
            development: cfg!(debug_assertions),
        }
    }

    pub fn check(
        &self,
        command: &str,
        native_label: &str,
        caller_url: Option<&str>,
    ) -> Result<(), CallerDenied> {
        if !command.starts_with("firewall_migration_") {
            return Ok(());
        }
        if native_label != "main" {
            return Err(CallerDenied);
        }
        if self.allows_navigation(caller_url.ok_or(CallerDenied)?) {
            Ok(())
        } else {
            Err(CallerDenied)
        }
    }

    /// Shared origin predicate for the native main window navigation lock.
    pub fn allows_navigation(&self, raw: &str) -> bool {
        self.navigation_origin(raw).is_ok()
    }

    fn navigation_origin(&self, raw: &str) -> Result<(), CallerDenied> {
        // Reject parser repairs and encoded authority aliases before URL normalization.
        if raw
            .bytes()
            .any(|b| b.is_ascii_control() || b.is_ascii_whitespace() || b == b'\\')
        {
            return Err(CallerDenied);
        }
        let (_, rest) = raw.split_once("://").ok_or(CallerDenied)?;
        let authority = rest.split(['/', '?', '#']).next().ok_or(CallerDenied)?;
        let url = url::Url::parse(raw).map_err(|_| CallerDenied)?;
        let (scheme, host, port) = match self.asset {
            AssetOrigin::Tauri => ("tauri", "localhost", None),
            AssetOrigin::Http => ("http", "tauri.localhost", Some(80)),
            AssetOrigin::Https => ("https", "tauri.localhost", Some(443)),
        };
        let matches = |scheme: &str, host: &str, port: Option<u16>| {
            url.scheme() == scheme
                && url.host_str() == Some(host)
                && url.port_or_known_default() == port
                && (authority.eq_ignore_ascii_case(host)
                    || port.is_some_and(|p| authority.eq_ignore_ascii_case(&format!("{host}:{p}"))))
        };
        if matches(scheme, host, port)
            || (self.development && matches("http", "localhost", Some(1420)))
        {
            Ok(())
        } else {
            Err(CallerDenied)
        }
    }
}
