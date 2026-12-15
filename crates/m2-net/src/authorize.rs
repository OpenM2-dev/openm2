//! A sign-in's authorization request at an OpenID Connect provider, and
//! the redirect that answers it (`docs/specs/protocol/openm2/session.md`,
//! "Signing in with a provider"): the authorization code flow with PKCE
//! (S256), a random state and the server's nonce. The desktop's sign-in in
//! the system's browser (`signin`) and a page's in a window of its own
//! ([`crate::web`]) both build and read it here. Each finds its own random
//! bytes and SHA-256, and its own redirect.
//!
//! - **The endpoint** must be `https`; plain `http` only on the loopback
//!   address, and only when the game server is on this machine too (a
//!   server elsewhere must not point the browser at local services).
//! - **The redirect** counts only with the request's state; a provider's
//!   error comes back as its code alone, in letters, digits and `_`.

use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use m2_core::SignInProvider;
use secrecy::SecretString;
use url::Url;

/// How long a sign-in waits for the provider's redirect by default.
pub const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(300);

/// The random bytes of a PKCE code verifier: 43 characters of base64url
/// (RFC 7636).
pub const VERIFIER_BYTES: usize = 32;

/// The random bytes of a state.
pub const STATE_BYTES: usize = 16;

/// What the provider is asked to show at a sign-in: OpenID Connect's
/// `prompt`, from the settings file's `sign_in_prompt` (`docs/specs/client.md`).
/// Without one, a provider that remembers the player signs them in at once,
/// so the same account comes back every time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignInPrompt {
    /// `login`: its sign-in again, where another account can be chosen.
    Login,
    /// `select_account`: its choice of account.
    SelectAccount,
}

impl SignInPrompt {
    /// The parameter's value.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Login => "login",
            Self::SelectAccount => "select_account",
        }
    }
}

impl std::str::FromStr for SignInPrompt {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text {
            "login" => Ok(Self::Login),
            "select_account" => Ok(Self::SelectAccount),
            _ => Err(format!("{text:?} is not `login` or `select_account`")),
        }
    }
}

/// True for a host on this machine: `localhost` or a loopback address.
pub fn is_loopback_host(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

/// The provider's authorization endpoint, when it is one to open: `https`,
/// or plain `http` on the loopback address when the game server is on this
/// machine (`local_server`); with a host and no user name or password.
pub fn endpoint(provider: &SignInProvider, local_server: bool) -> Option<Url> {
    let url = Url::parse(&provider.authorize).ok()?;
    let scheme_ok = match url.scheme() {
        "https" => true,
        "http" => local_server && url.host_str().is_some_and(is_loopback_host),
        _ => false,
    };
    let plain = url.username().is_empty() && url.password().is_none() && url.host().is_some();
    (scheme_ok && plain).then_some(url)
}

/// Bytes as unpadded base64url, as PKCE writes its verifier and challenge:
/// 43 characters for 32 bytes.
pub fn encode(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// What an authorization request carries besides the endpoint.
#[derive(Debug, Clone, Copy)]
pub struct Request<'a> {
    /// The provider, as the server offers it: its `client_id`.
    pub provider: &'a SignInProvider,
    /// The server's nonce, for the ID token.
    pub nonce: &'a str,
    /// Where the provider sends the browser back.
    pub redirect: &'a str,
    /// The state, which the redirect must bring back.
    pub state: &'a str,
    /// The PKCE challenge: the verifier's SHA-256, [`encode`]d.
    pub challenge: &'a str,
    /// OpenID Connect's `prompt`, when the settings name one.
    pub prompt: Option<&'a str>,
}

impl Request<'_> {
    /// The request's address: `endpoint` (from [`endpoint`]) with the
    /// flow's parameters after its own.
    pub fn url(&self, mut endpoint: Url) -> String {
        endpoint
            .query_pairs_mut()
            .append_pair("response_type", "code")
            .append_pair("client_id", &self.provider.client_id)
            .append_pair("redirect_uri", self.redirect)
            .append_pair("scope", "openid")
            .append_pair("state", self.state)
            .append_pair("nonce", self.nonce)
            .append_pair("code_challenge", self.challenge)
            .append_pair("code_challenge_method", "S256");
        if let Some(prompt) = self.prompt {
            endpoint.query_pairs_mut().append_pair("prompt", prompt);
        }
        endpoint.into()
    }
}

/// What the provider's redirect brought back.
#[derive(Debug)]
pub enum Answer {
    /// The authorization code.
    Code(SecretString),
    /// The provider's error code, as [`shown`] writes it.
    Refused(String),
}

/// The redirect's query (without its `?`) read for `state`: the code, or
/// the provider's error. None for another state or none, or neither a code
/// nor an error.
pub fn answer(query: &str, state: &str) -> Option<Answer> {
    let (mut given, mut code, mut error) = (None, None, None);
    for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
        match &*key {
            "state" => given = Some(value.into_owned()),
            "code" => code = Some(value.into_owned()),
            "error" => error = Some(value.into_owned()),
            _ => {}
        }
    }
    if given.as_deref() != Some(state) {
        return None;
    }
    match (code, error) {
        (_, Some(error)) => Some(Answer::Refused(shown(&error))),
        (Some(code), None) if !code.is_empty() => Some(Answer::Code(SecretString::from(code))),
        _ => None,
    }
}

/// A provider's error code for a message: letters, digits and `_`, at most
/// 64.
pub fn shown(error: &str) -> String {
    error
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .take(64)
        .collect()
}

#[cfg(test)]
mod tests {
    use secrecy::ExposeSecret as _;

    use super::*;

    fn provider(authorize: &str) -> SignInProvider {
        SignInProvider {
            id: "example".to_owned(),
            name: "Example ID".to_owned(),
            authorize: authorize.to_owned(),
            client_id: "openm2".to_owned(),
        }
    }

    #[test]
    fn endpoints_are_https_or_this_machine_for_a_server_here() {
        let open = |authorize: &str, local: bool| endpoint(&provider(authorize), local).is_some();
        assert!(open("https://id.example/authorize", false));
        assert!(open("http://127.0.0.1:8080/authorize", true));
        assert!(open("http://localhost/authorize", true));
        assert!(open("http://[::1]:8080/authorize", true));
        assert!(!open("http://127.0.0.1:8080/authorize", false));
        assert!(!open("http://id.example/authorize", true));
        assert!(!open("https://user:pass@id.example/authorize", false));
        assert!(!open("file:///etc/passwd", true));
        assert!(!open("javascript:alert(1)", true));
        assert!(!open("not a url", true));
    }

    #[test]
    fn a_request_carries_pkce_state_nonce_and_its_redirect() {
        let provider = provider("https://id.example/authorize?tenant=x");
        let request = Request {
            provider: &provider,
            nonce: "n0nce",
            redirect: "https://play.example/signin.html",
            state: "st4te",
            challenge: "ch4llenge",
            prompt: Some("login"),
        };
        let url = Url::parse(&request.url(endpoint(&provider, false).unwrap())).unwrap();
        let pairs: Vec<(String, String)> = url.query_pairs().into_owned().collect();
        let expected = [
            ("tenant", "x"),
            ("response_type", "code"),
            ("client_id", "openm2"),
            ("redirect_uri", "https://play.example/signin.html"),
            ("scope", "openid"),
            ("state", "st4te"),
            ("nonce", "n0nce"),
            ("code_challenge", "ch4llenge"),
            ("code_challenge_method", "S256"),
            ("prompt", "login"),
        ];
        let pairs: Vec<(&str, &str)> = pairs.iter().map(|(k, v)| (&**k, &**v)).collect();
        assert_eq!(pairs, expected);
    }

    #[test]
    fn the_redirect_counts_only_with_its_state() {
        let code = |query: &str| match answer(query, "st4te") {
            Some(Answer::Code(code)) => Some(code.expose_secret().to_owned()),
            _ => None,
        };
        assert_eq!(code("code=4%2F0Ab&state=st4te").as_deref(), Some("4/0Ab"));
        assert_eq!(code("state=st4te&code=c&iss=x").as_deref(), Some("c"));
        for stray in [
            "code=c&state=other",
            "code=c",
            "code=c&state=",
            "code=&state=st4te",
            "state=st4te",
            "",
        ] {
            assert!(answer(stray, "st4te").is_none(), "{stray}");
        }
        let Some(Answer::Refused(error)) =
            answer("error=access_denied%3Cb%3E&state=st4te&code=c", "st4te")
        else {
            panic!("an error wins over a code");
        };
        assert_eq!(error, "access_deniedb");
        assert_eq!(encode(&[0xFB, 0xFF]), "-_8");
    }
}
