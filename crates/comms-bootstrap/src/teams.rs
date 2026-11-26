//! The Microsoft Teams backend (Graph) and its sign-in. Compiled with the `teams` feature.

use std::sync::Arc;

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use comms_app::AppHandle;
use comms_auth::{AuthConfig, AuthError, DeviceCodePrompt, KeyringStore, Session};
use comms_provider_api::ProviderError;
use comms_provider_msgraph::{AccessTokenSource, MsGraphProvider};
use comms_storage::Store;

use crate::browser::open_in_browser;
use crate::{ChannelAccess, Paths, Settings, core_config};

/// Adapts the auth session to what the Graph client needs.
struct SessionTokens(Arc<Session>);

#[async_trait]
impl AccessTokenSource for SessionTokens {
    async fn access_token(&self) -> Result<String, ProviderError> {
        self.0.access_token().await.map_err(|e| match e {
            AuthError::Network(message) => ProviderError::Network {
                may_have_reached_server: false,
                message,
            },
            _ => ProviderError::Unauthorized,
        })
    }

    async fn invalidate(&self) {
        self.0.invalidate().await;
    }
}

/// The sign-in configuration the settings describe.
fn auth_config(settings: &Settings) -> Result<AuthConfig> {
    let Some(client_id) = settings.client_id.clone() else {
        bail!(
            "no client_id configured.\n\
             Register an Entra app (see docs/setup-entra.md) and set `client_id` in {} \
             or the COMMS_CLIENT_ID environment variable. \
             Use `comms --demo` to try the interface without signing in.",
            Paths::discover()?.config_file.display()
        );
    };
    Ok(AuthConfig::new(
        client_id,
        settings.tenant.clone(),
        settings.scopes(),
    ))
}

/// Build an authentication session from the settings (does not sign in).
pub fn make_session(settings: &Settings) -> Result<Arc<Session>> {
    let cfg = auth_config(settings)?;
    let store = KeyringStore::new(&cfg.account_key())?;
    Ok(Arc::new(Session::new(cfg, Arc::new(store))?))
}

/// `comms admin-consent`: what an organisation's administrator needs to approve
/// Comms, for the configured app registration and `channels` setting. Contains
/// nothing but the config's own values, so it fits any organisation.
pub fn admin_consent_request(settings: &Settings) -> Result<String> {
    use comms_provider_msgraph::scopes::purpose;
    use std::fmt::Write as _;

    let cfg = auth_config(settings)?;
    let url = cfg.admin_consent_url("http://localhost")?;
    let graph: Vec<&str> = cfg
        .scopes
        .iter()
        .map(String::as_str)
        .filter(|s| !matches!(*s, "openid" | "profile" | "offline_access"))
        .collect();
    let width = graph.iter().map(|s| s.len()).max().unwrap_or(0);

    let mut out = String::new();
    let w = &mut out;
    writeln!(
        w,
        "Application:              Comms, a terminal client for Microsoft Teams"
    )?;
    writeln!(w, "Application (client) ID:  {}", cfg.client_id)?;
    writeln!(
        w,
        "Source code:              {}",
        env!("CARGO_PKG_REPOSITORY")
    )?;
    writeln!(
        w,
        "Kind:                     public client (desktop app), no client secret,"
    )?;
    writeln!(
        w,
        "                          delegated permissions only: it acts as the signed-in"
    )?;
    writeln!(
        w,
        "                          user and reaches only what that user can already see."
    )?;
    writeln!(
        w,
        "\nMicrosoft Graph delegated permissions (plus openid, profile, offline_access):"
    )?;
    for s in &graph {
        let (what, admin) = purpose(s).unwrap_or(("", false));
        let flag = if admin {
            "  [always needs admin consent]"
        } else {
            ""
        };
        writeln!(w, "  {s:<width$}  {what}{flag}")?;
    }
    writeln!(
        w,
        "\nTo approve it for the whole organisation, an administrator who may grant"
    )?;
    writeln!(
        w,
        "tenant-wide consent opens this address and accepts. Afterwards the browser"
    )?;
    writeln!(
        w,
        "goes to a localhost page that does not load; that is expected.\n"
    )?;
    writeln!(w, "  {url}")?;
    writeln!(
        w,
        "\nTo approve it for one user only, grant the same delegated permissions with"
    )?;
    writeln!(
        w,
        "consentType \"Principal\" (Microsoft Graph: POST /oauth2PermissionGrants)."
    )?;
    writeln!(
        w,
        "\nIf the organisation prefers to own the registration: register a public client"
    )?;
    writeln!(
        w,
        "(redirect URI http://localhost under \"Mobile and desktop applications\", public"
    )?;
    writeln!(
        w,
        "client flows allowed), add and consent the permissions above, and give the user"
    )?;
    writeln!(w, "its client ID for the Comms config.")?;
    Ok(out)
}

/// Sign in interactively. Prints instructions through `say`.
pub async fn login(session: &Session, device_code: bool, say: impl Fn(&str)) -> Result<()> {
    let res = if device_code {
        session
            .login_device_code(|p: &DeviceCodePrompt| {
                say(&format!(
                    "To sign in, open {} and enter the code {}",
                    p.verification_uri, p.user_code
                ));
            })
            .await
    } else {
        session
            .login_browser(|url| {
                if open_in_browser(url) {
                    say("Opening your browser to sign in...");
                } else {
                    say("Open this address in a browser to sign in:");
                }
                say(url);
                say("Waiting for sign-in to complete (Ctrl+C to cancel)...");
            })
            .await
    };
    res.map_err(explain_auth_error)
}

/// Turn an auth failure into an error that includes advice when we have any.
pub fn explain_auth_error(e: AuthError) -> anyhow::Error {
    match e.hint() {
        Some(h) => anyhow::anyhow!("{e}\n\n{h}"),
        None => e.into(),
    }
}

/// The real backend. Requires a stored sign-in (see [`login`]).
pub async fn start_graph(settings: &Settings, session: Arc<Session>) -> Result<AppHandle> {
    if !session.is_signed_in().await.map_err(explain_auth_error)? {
        bail!("not signed in. Run `comms login` first.");
    }
    let paths = Paths::discover()?;
    let store = Store::open(&paths.database)
        .await
        .context("opening the local database")?;
    let provider = MsGraphProvider::new(Arc::new(SessionTokens(session)))?
        .with_channels(settings.channels != ChannelAccess::Off);
    Ok(AppHandle::start(Arc::new(provider), store, core_config(settings)).await?)
}

/// `comms login`: build the session from the settings and sign in.
pub async fn teams_login(settings: &Settings, device_code: bool, say: impl Fn(&str)) -> Result<()> {
    let session = make_session(settings)?;
    login(&session, device_code, say).await
}

/// Start the Teams backend, signing in first (interactively) if needed.
pub async fn start_teams(settings: &Settings, say: impl Fn(&str)) -> Result<AppHandle> {
    let session = make_session(settings)?;
    if !session.is_signed_in().await.map_err(explain_auth_error)? {
        say("You are not signed in yet.");
        login(&session, false, &say).await?;
    }
    start_graph(settings, session).await
}

/// Forget the stored sign-in. Returns what was done.
pub(crate) async fn teams_logout(settings: &Settings) -> Result<Option<String>> {
    if settings.client_id.is_none() {
        return Ok(None);
    }
    let session = make_session(settings)?;
    session.logout().await.map_err(explain_auth_error)?;
    Ok(Some(
        "Removed the stored sign-in from the system keyring.".to_owned(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_client_id_gives_actionable_guidance() {
        let err = make_session(&Settings::default())
            .map(|_| ())
            .unwrap_err()
            .to_string();
        assert!(err.contains("client_id") && err.contains("--demo"), "{err}");
    }

    #[test]
    fn admin_consent_request_lists_exactly_the_requested_permissions() {
        let mut s = Settings {
            client_id: Some("11111111-2222-3333-4444-555555555555".into()),
            tenant: "contoso.onmicrosoft.com".into(),
            channels: ChannelAccess::Off,
            ..Settings::default()
        };
        let text = admin_consent_request(&s).unwrap();
        assert!(
            text.contains("11111111-2222-3333-4444-555555555555"),
            "{text}"
        );
        assert!(
            text.contains("/contoso.onmicrosoft.com/v2.0/adminconsent?"),
            "{text}"
        );
        assert!(
            text.contains("Chat.Read ") && text.contains("ChatMessage.Send"),
            "{text}"
        );
        assert!(
            !text.contains("Channel") && !text.contains("[always"),
            "{text}"
        );

        s.channels = ChannelAccess::Read;
        let text = admin_consent_request(&s).unwrap();
        assert!(
            text.contains("ChannelMessage.Read.All") && text.contains("[always"),
            "{text}"
        );
    }
}
