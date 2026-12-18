//! Where updates come from: a repository's releases on GitHub, the start of
//! its installers' names and, for a private repository, a token. The token
//! goes to GitHub's API alone, never to the host a download is sent on to.

use std::sync::Arc;

/// GitHub's API: the only host a token is ever sent to.
pub const API_HOST: &str = "api.github.com";

/// The API version the requests are written for.
const API_VERSION: &str = "2022-11-28";

/// What an edition of the app updates from.
#[derive(Debug, Clone, Default)]
pub enum Updates {
    /// The app's own public releases.
    #[default]
    App,
    /// An edition's own releases.
    From(UpdateSource),
    /// The app's own releases, each with the add-on's file for it from the add-on's
    /// releases: one without is not offered, since the add-on would not open in it.
    AppWith(UpdateSource),
    /// No check at all (an edition that cannot read its releases now).
    Off,
}

/// Told how GitHub answered the releases request of a check.
pub type Answered = Arc<dyn Fn(&Access) + Send + Sync>;

/// A repository's releases.
#[derive(Clone)]
pub struct UpdateSource {
    /// `owner/name` on GitHub.
    pub repo: String,
    /// The start of the installers' names: `Fades` for
    /// `Fades_1.2.3_apple_universal.dmg`.
    pub asset_prefix: String,
    /// The product's name, as the notice shows it.
    pub product: String,
    /// A GitHub token, sent to [`API_HOST`] alone.
    pub token: Option<String>,
    /// Told how GitHub answered, at every check.
    pub answered: Option<Answered>,
}

impl std::fmt::Debug for UpdateSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UpdateSource")
            .field("repo", &self.repo)
            .field("asset_prefix", &self.asset_prefix)
            .field("product", &self.product)
            .field("token", &self.token.as_ref().map(|_| "…"))
            .finish_non_exhaustive()
    }
}

impl UpdateSource {
    pub fn new(repo: &str, asset_prefix: &str, product: &str) -> Self {
        Self {
            repo: repo.to_owned(),
            asset_prefix: asset_prefix.to_owned(),
            product: product.to_owned(),
            token: None,
            answered: None,
        }
    }

    /// The app's own: its public repository, no token.
    pub fn app() -> Self {
        Self::new(super::super::REPO, "Fades", "Fades")
    }

    #[must_use]
    pub fn with_token(mut self, token: &str) -> Self {
        let token = token.trim();
        self.token = (!token.is_empty()).then(|| token.to_owned());
        self
    }

    #[must_use]
    pub fn on_answer(mut self, answered: Answered) -> Self {
        self.answered = Some(answered);
        self
    }

    /// The list of the repository's releases, newest first.
    pub fn releases_url(&self) -> String {
        format!(
            "https://{API_HOST}/repos/{}/releases?per_page=30",
            self.repo
        )
    }

    /// Where the asset `id` is downloaded from (GitHub sends the download
    /// on to another host).
    pub fn asset_url(&self, id: u64) -> String {
        format!(
            "https://{API_HOST}/repos/{}/releases/assets/{id}",
            self.repo
        )
    }

    /// The headers of a GET of `url` that accepts `accept`: the token only
    /// when `url` is GitHub's API.
    pub fn headers(&self, url: &str, accept: &str) -> Vec<(String, String)> {
        let mut headers = vec![
            ("Accept".to_owned(), accept.to_owned()),
            ("User-Agent".to_owned(), crate::retag::http::user_agent()),
        ];
        if host(url) == Some(API_HOST) {
            headers.push(("X-GitHub-Api-Version".to_owned(), API_VERSION.to_owned()));
            if let Some(token) = &self.token {
                headers.push(("Authorization".to_owned(), format!("Bearer {token}")));
            }
        }
        headers
    }

    pub(super) fn tell(&self, access: &Access) {
        if let Some(answered) = &self.answered {
            answered(access);
        }
    }
}

/// The host of an `https` address; `None` for any other scheme.
pub fn host(url: &str) -> Option<&str> {
    let rest = url.strip_prefix("https://")?;
    rest.split(['/', '?', '#']).next().filter(|h| !h.is_empty())
}

/// How GitHub answered a request for the releases.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Access {
    /// The releases were read; the token's end, when GitHub gave it
    /// (`2027-01-31 10:00:00 UTC`).
    Works { expires: Option<String> },
    /// GitHub does not accept the token: wrong, revoked or expired.
    Refused,
    /// The token is accepted but cannot see the repository: not chosen for
    /// it, or still waiting for its owner's approval.
    NoAccess,
    /// No answer, or another one (offline, GitHub down, too many requests).
    Failed(String),
}

impl Access {
    /// The answer of status `status`, with the token's end GitHub sent
    /// (its `github-authentication-token-expiration` header).
    pub fn of(status: u16, expires: Option<&str>) -> Self {
        match status {
            200..=299 => Self::Works {
                expires: expires
                    .map(str::trim)
                    .filter(|e| !e.is_empty())
                    .map(str::to_owned),
            },
            401 => Self::Refused,
            403 | 404 => Self::NoAccess,
            other => Self::Failed(format!(
                "{} {other}. {}",
                crate::i18n::tr("GitHub answered"),
                crate::i18n::tr("Try again later.")
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn auth(headers: &[(String, String)]) -> Option<&str> {
        headers
            .iter()
            .find(|(k, _)| k == "Authorization")
            .map(|(_, v)| v.as_str())
    }

    #[test]
    fn the_token_goes_to_githubs_api_alone() {
        let source = UpdateSource::new("o/r", "R", "R").with_token("  tok  ");
        let api = source.asset_url(7);
        assert_eq!(api, "https://api.github.com/repos/o/r/releases/assets/7");
        assert_eq!(
            auth(&source.headers(&api, "application/octet-stream")),
            Some("Bearer tok")
        );
        for elsewhere in [
            "https://objects.githubusercontent.com/x?sig=1",
            "https://release-assets.githubusercontent.com/x",
            "https://api.github.com.example.com/repos",
            "https://user@api.github.com/repos",
            "https://api.github.com:8443/repos",
            "http://api.github.com/repos",
            "https://API.GITHUB.COM/repos",
        ] {
            assert_eq!(auth(&source.headers(elsewhere, "*/*")), None, "{elsewhere}");
        }
        let none = UpdateSource::app().with_token(" ");
        assert_eq!(none.token, None);
        assert_eq!(auth(&none.headers(&api, "*/*")), None);
    }

    #[test]
    fn the_token_never_shows_in_the_log() {
        let source = UpdateSource::new("o/r", "R", "R").with_token("secret");
        assert!(!format!("{source:?}").contains("secret"));
    }

    #[test]
    fn hosts_are_read_from_https_addresses_only() {
        assert_eq!(host("https://api.github.com"), Some("api.github.com"));
        assert_eq!(host("https://api.github.com/x?y#z"), Some("api.github.com"));
        assert_eq!(host("https://"), None);
        assert_eq!(host("ftp://api.github.com/"), None);
    }

    #[test]
    fn githubs_answers_tell_how_the_token_fares() {
        assert_eq!(
            Access::of(200, Some(" 2027-01-31 10:00:00 UTC ")),
            Access::Works {
                expires: Some("2027-01-31 10:00:00 UTC".into())
            }
        );
        assert_eq!(Access::of(200, Some("")), Access::Works { expires: None });
        assert_eq!(Access::of(401, None), Access::Refused);
        assert_eq!(Access::of(404, None), Access::NoAccess);
        assert_eq!(Access::of(403, None), Access::NoAccess);
        assert_eq!(
            Access::of(502, None),
            Access::Failed("GitHub answered 502. Try again later.".into())
        );
    }
}
