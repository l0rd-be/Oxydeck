//! What the environment sets at start-up: the `OXYDECK_*` variables, each also read from a file (`_FILE`).
use anyhow::{Context, Result, bail};
use base64::Engine;
use serde::{Deserialize, Serialize};
use std::{net::SocketAddr, path::PathBuf, time::Duration};

use crate::ENV_PREFIX;

/// No `Debug`: the secret would end up in the logs.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct OidcConfig {
    pub issuer: String,
    pub client_id: String,
    pub client_secret: String,
    /// Group allowed to sign in.
    pub allowed_group: String,
    /// Group whose members are global admins; empty = none. It does not exempt from the allowed group.
    pub admin_group: String,
    // Optional: empty = default value.
    pub name: String,
    pub scopes: String,
    pub groups_claim: String,
}

impl OidcConfig {
    pub const NAME: &str = "OpenID Connect";
    pub const SCOPES: &str = "openid profile groups";
    pub const GROUPS_CLAIM: &str = "groups";

    /// Provider name, shown on the sign-in button.
    pub fn name(&self) -> &str {
        Some(self.name.trim()).filter(|s| !s.is_empty()).unwrap_or(Self::NAME)
    }

    /// Requested scopes, separated by a space; `openid` is added if missing, as it is mandatory.
    pub fn scopes(&self) -> String {
        let raw = Some(self.scopes.trim()).filter(|s| !s.is_empty()).unwrap_or(Self::SCOPES);
        let mut list: Vec<&str> = raw.split([' ', ',']).filter(|s| !s.is_empty()).collect();
        if !list.contains(&"openid") {
            list.insert(0, "openid");
        }
        list.join(" ")
    }

    /// ID token field that holds the groups.
    pub fn groups_claim(&self) -> &str {
        Some(self.groups_claim.trim()).filter(|s| !s.is_empty()).unwrap_or(Self::GROUPS_CLAIM)
    }
}

/// Keycloak may prefix groups with "/".
pub fn clean_group(raw: &str) -> String {
    raw.trim().trim_start_matches('/').to_string()
}

#[derive(Clone)]
pub struct Config {
    pub listen: SocketAddr,
    pub data_dir: PathBuf,
    pub secret_key: [u8; 32],
    pub public_url: String,
    /// Polling period until one is chosen in the settings.
    pub poll: Duration,
    pub admin_user: Option<String>,
    pub admin_password_hash: Option<String>,
    pub auth_none: bool,
    pub oidc: Option<OidcConfig>,
    /// Made-up Oxydeck update, to show its banner in the demo.
    pub demo_release: Option<String>,
}

/// Variables by name, without the prefix; the tests give their own.
type Env<'a> = &'a dyn Fn(&str) -> Option<String>;

/// `OXYDECK_<NAME>`, or the content of the file named by `OXYDECK_<NAME>_FILE` (mounted secrets).
/// A file that can't be read is an error: taken as unset, it could leave the first-run setup open to anyone.
fn var(env: Env, name: &str) -> Result<Option<String>> {
    let filled = |v: String| Some(v.trim().to_string()).filter(|v| !v.is_empty());
    if let Some(direct) = env(name).and_then(filled) {
        return Ok(Some(direct));
    }
    let Some(path) = env(&format!("{name}_FILE")).and_then(filled) else { return Ok(None) };
    let content =
        std::fs::read_to_string(&path).with_context(|| format!("{ENV_PREFIX}{name}_FILE: can't read {path}"))?;
    match filled(content) {
        Some(v) => Ok(Some(v)),
        None => bail!("{ENV_PREFIX}{name}_FILE: {path} is empty"),
    }
}

/// Address seen by the browser, without a trailing "/".
fn parse_public_url(raw: &str) -> Result<String> {
    let bad = || format!("{ENV_PREFIX}PUBLIC_URL must be an address like https://oxydeck.example.org, not “{raw}”");
    let url = reqwest::Url::parse(raw).with_context(bad)?;
    if !matches!(url.scheme(), "http" | "https") || url.query().is_some() || url.fragment().is_some() {
        bail!(bad());
    }
    Ok(url.as_str().trim_end_matches('/').to_string())
}

pub fn decode_key(raw: &str) -> Result<[u8; 32]> {
    let bytes = base64::engine::general_purpose::STANDARD.decode(raw.trim()).context("SECRET_KEY must be base64")?;
    bytes.try_into().map_err(|b: Vec<u8>| anyhow::anyhow!("SECRET_KEY must be 32 bytes, not {}", b.len()))
}

impl Config {
    pub fn from_env() -> Result<Self> {
        Self::read(&|name| std::env::var(format!("{ENV_PREFIX}{name}")).ok())
    }

    fn read(env: Env) -> Result<Self> {
        let var = |name: &str| var(env, name);
        let or = |name: &str, default: &str| anyhow::Ok(var(name)?.unwrap_or_else(|| default.into()));
        let needed =
            |name: &str, with: &str| var(name)?.with_context(|| format!("{ENV_PREFIX}{name} is required{with}"));
        let secret_key = decode_key(&needed("SECRET_KEY", "")?)?;
        let poll_secs: u64 = or("POLL_SECS", "5")?.parse().with_context(|| format!("{ENV_PREFIX}POLL_SECS"))?;
        let (admin_user, admin_password_hash) = (var("ADMIN_USER")?, var("ADMIN_PASSWORD_HASH")?);
        if admin_user.is_some() != admin_password_hash.is_some() {
            bail!("{ENV_PREFIX}ADMIN_USER and {ENV_PREFIX}ADMIN_PASSWORD_HASH go together: only one is set");
        }
        if admin_password_hash.as_deref().is_some_and(|h| !crate::web::auth::is_hash(h)) {
            bail!("{ENV_PREFIX}ADMIN_PASSWORD_HASH is not a hash given by `oxydeck hash-password`");
        }
        let with_issuer = " with OIDC_ISSUER";
        let allowed_group = || {
            let group = clean_group(&needed("OIDC_ALLOWED_GROUP", with_issuer)?);
            if group.is_empty() {
                bail!("{ENV_PREFIX}OIDC_ALLOWED_GROUP names no group");
            }
            Ok(group)
        };
        Ok(Config {
            listen: or("LISTEN", "0.0.0.0:8080")?.parse().with_context(|| format!("{ENV_PREFIX}LISTEN"))?,
            data_dir: or("DATA_DIR", "./data")?.into(),
            secret_key,
            public_url: parse_public_url(&or("PUBLIC_URL", "http://localhost:8080")?)?,
            poll: Duration::from_secs(poll_secs.max(1)),
            admin_user,
            admin_password_hash,
            auth_none: var("AUTH")?.as_deref() == Some("none"),
            oidc: match var("OIDC_ISSUER")? {
                None => None,
                Some(issuer) => Some(OidcConfig {
                    issuer: issuer.trim_end_matches('/').to_string(),
                    client_id: needed("OIDC_CLIENT_ID", with_issuer)?,
                    client_secret: needed("OIDC_CLIENT_SECRET", with_issuer)?,
                    allowed_group: allowed_group()?,
                    admin_group: clean_group(&or("OIDC_ADMIN_GROUP", "")?),
                    name: or("OIDC_NAME", "")?,
                    scopes: or("OIDC_SCOPES", "")?,
                    groups_claim: or("OIDC_GROUPS_CLAIM", "")?,
                }),
            },
            demo_release: var("DEMO_RELEASE")?,
        })
    }

    /// A local account is set by the environment.
    pub fn has_env_account(&self) -> bool {
        self.admin_user.is_some() && self.admin_password_hash.is_some()
    }

    pub fn secure_cookies(&self) -> bool {
        self.public_url.starts_with("https://")
    }

    #[cfg(test)]
    pub fn for_tests() -> Self {
        Config {
            listen: "127.0.0.1:0".parse().unwrap(),
            data_dir: ".".into(),
            secret_key: [7; 32],
            public_url: "http://localhost:8080".into(),
            poll: Duration::from_secs(5),
            admin_user: Some("admin".into()),
            admin_password_hash: Some(crate::web::auth::hash_password("secret").unwrap()),
            auth_none: false,
            oidc: None,
            demo_release: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oidc_optional_settings_have_defaults() {
        let mut c = OidcConfig::default();
        assert_eq!(
            (c.name(), c.scopes().as_str(), c.groups_claim()),
            ("OpenID Connect", "openid profile groups", "groups")
        );
        c.scopes = " profile, email ".into();
        assert_eq!(c.scopes(), "openid profile email");
    }

    /// Configuration read from these variables, plus a valid key.
    fn read(vars: &[(&str, &str)]) -> Result<Config> {
        let key = base64::engine::general_purpose::STANDARD.encode([1u8; 32]);
        Config::read(&|name| {
            let given = vars.iter().find(|(n, _)| *n == name).map(|(_, v)| v.to_string());
            given.or_else(|| (name == "SECRET_KEY").then(|| key.clone()))
        })
    }

    fn refusal(vars: &[(&str, &str)]) -> String {
        format!("{:#}", read(vars).err().expect("start-up must be refused"))
    }

    #[test]
    fn a_secret_file_that_cannot_be_read_stops_the_start_up() {
        let dir = std::env::temp_dir().join(format!("oxydeck-config-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = |name: &str, content: &str| {
            let path = dir.join(name);
            std::fs::write(&path, content).unwrap();
            path.to_str().unwrap().to_string()
        };
        let hash = file("hash", &format!("{}\n", crate::web::auth::hash_password("correct horse").unwrap()));
        let ok = read(&[("ADMIN_USER", "admin"), ("ADMIN_PASSWORD_HASH_FILE", &hash)]).unwrap();
        assert!(ok.has_env_account());

        let missing = dir.join("missing");
        let missing = refusal(&[("ADMIN_USER", "admin"), ("ADMIN_PASSWORD_HASH_FILE", missing.to_str().unwrap())]);
        assert!(missing.contains("OXYDECK_ADMIN_PASSWORD_HASH_FILE: can't read"), "{missing}");
        let empty = refusal(&[
            ("OIDC_CLIENT_SECRET_FILE", &file("empty", " \n")),
            ("OIDC_ISSUER", "https://sso.example.org"),
            ("OIDC_CLIENT_ID", "c"),
        ]);
        assert!(empty.contains("is empty"), "{empty}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn groups_may_be_written_as_keycloak_paths() {
        let with = |group| {
            [
                ("OIDC_ISSUER", "https://sso.example.org"),
                ("OIDC_CLIENT_ID", "c"),
                ("OIDC_CLIENT_SECRET", "s"),
                ("OIDC_ALLOWED_GROUP", group),
                ("OIDC_ADMIN_GROUP", "/Admins"),
            ]
        };
        let oidc = read(&with("/Oxydeck")).unwrap().oidc.unwrap();
        assert_eq!((oidc.allowed_group.as_str(), oidc.admin_group.as_str()), ("Oxydeck", "Admins"));
        assert!(refusal(&with("/")).contains("OIDC_ALLOWED_GROUP names no group"));
    }

    #[test]
    fn half_an_admin_account_stops_the_start_up() {
        assert!(!read(&[]).unwrap().has_env_account());
        assert!(!read(&[("ADMIN_USER", ""), ("ADMIN_PASSWORD_HASH", "")]).unwrap().has_env_account());
        for half in [("ADMIN_USER", "admin"), ("ADMIN_PASSWORD_HASH", "$argon2id$x")] {
            assert!(refusal(&[half]).contains("go together"), "{half:?}");
        }
        assert!(refusal(&[("ADMIN_USER", "admin"), ("ADMIN_PASSWORD_HASH", "plain password")]).contains("not a hash"));
    }

    #[test]
    fn the_public_url_must_be_an_address() {
        let url = |raw: &str| read(&[("PUBLIC_URL", raw)]).map(|c| c.public_url);
        assert_eq!(url("").unwrap(), "http://localhost:8080");
        assert_eq!(url("https://dl.example.org/").unwrap(), "https://dl.example.org");
        assert_eq!(url("https://DL.example.org:443").unwrap(), "https://dl.example.org");
        for bad in
            ["dl.example.org", "localhost:8080", "ftp://dl.example.org", "https://dl.example.org/?a=1", "https://"]
        {
            assert!(url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn key_must_be_32_bytes() {
        assert!(decode_key("c2hvcnQ=").is_err());
        let ok = base64::engine::general_purpose::STANDARD.encode([1u8; 32]);
        assert_eq!(decode_key(&ok).unwrap(), [1u8; 32]);
    }
}
