//! The check before a renewal, which the library has no hook for: GitHub is asked again
//! whether the person is admitted, before the library sees the refresh token (spec #360,
//! decisions 22 and 23).

use std::time::{Duration, SystemTime};

use http::{HeaderValue, StatusCode, header};
use lambda_http::{Body, Response};
use oauth_as::{
    store::{RevocationWindow, Storage},
    token::{RefreshTokenRecord, RefreshTokenState},
};
use url::form_urlencoded;

use crate::{Issuer, github::Failed, token_error};

/// How long the library hands a renewal's answer back again for the refresh token it
/// spent, and for the one it gave: fixed, and no setting (spec #360, decision 24). With
/// no window the library spends a refresh token before it signs, so a renewal whose
/// signing failed could never be tried again; within it, [`Issuer::renewal`] asks GitHub
/// again before the stored answer is handed back.
pub const RETRY: Duration = Duration::from_secs(30);

/// The one value of `name` in a form, or `None` where there is none or more than one.
fn one(form: &[(String, String)], name: &str) -> Option<String> {
    let mut found = form.iter().filter(|(key, _)| key == name);
    let first = found.next()?;
    found.next().is_none().then(|| first.1.clone())
}

fn unavailable(why: &str) -> Response<Body> {
    let status = StatusCode::SERVICE_UNAVAILABLE;
    let mut answer = token_error(status, "temporarily_unavailable", why);
    let soon = HeaderValue::from_static("5");
    answer.headers_mut().insert(header::RETRY_AFTER, soon);
    answer
}

impl Issuer {
    /// `None` lets a request to the token endpoint go on to the library; an answer is the
    /// refusal of a renewal.
    ///
    /// A person no longer admitted is refused for good, and the family of tokens is
    /// revoked. When GitHub cannot be asked nothing is spent, and the same refresh token
    /// renews later.
    pub(crate) async fn renewal(&self, body: &[u8]) -> Option<Response<Body>> {
        let form: Vec<_> = form_urlencoded::parse(body).into_owned().collect();
        if one(&form, "grant_type").as_deref() != Some("refresh_token") {
            return None;
        }
        let token = one(&form, "refresh_token")?;
        let record = match self.store.get_refresh_token(&token).await {
            Ok(Some(record)) => record,
            // The library's to refuse.
            Ok(None) => return None,
            Err(error) => {
                tracing::error!(%error, "a refresh token could not be read");
                return Some(unavailable("the sign-in could not be read; try again"));
            }
        };
        // A spent token with no stored answer is a replay, which the library refuses and
        // answers by revoking the family.
        if record.state == RefreshTokenState::Spent && record.retry.is_none() {
            return None;
        }
        let resource = record.resource.join(" ");
        let subject = record.subject.as_deref().unwrap_or_default();
        match self.still_admitted(&record).await {
            Ok(Ok(login)) => {
                tracing::info!(resource, subject, login, "admitted at a renewal");
                None
            }
            Ok(Err(why)) => {
                tracing::info!(resource, subject, why, "refused at a renewal");
                if let Err(error) = self.revoke(&record).await {
                    tracing::error!(%error, "a sign-in could not be revoked");
                    return Some(unavailable("the sign-in could not be ended; try again"));
                }
                let why = "the sign-in has ended; sign in again";
                Some(token_error(StatusCode::BAD_REQUEST, "invalid_grant", why))
            }
            Err(Failed::Unreachable(why)) => {
                tracing::error!(
                    resource,
                    subject,
                    why,
                    "GitHub could not be asked at a renewal"
                );
                Some(unavailable("GitHub could not be asked; try again"))
            }
            // GitHub refuses the App itself: only its operator can put that right.
            Err(Failed::Refused(why)) => {
                tracing::error!(
                    resource,
                    subject,
                    why,
                    "GitHub refused the App at a renewal"
                );
                let status = StatusCode::INTERNAL_SERVER_ERROR;
                let why = "GitHub refused this issuer; tell its operator";
                Some(token_error(status, "server_error", why))
            }
        }
    }

    /// The person's login where they are still admitted to the resource of `record`, or
    /// why not.
    async fn still_admitted(
        &self,
        record: &RefreshTokenRecord,
    ) -> Result<Result<String, String>, Failed> {
        // Measured from the sign-in at GitHub, a moment before the library's own end of the
        // sign-in, which it measures from the code's exchange; and GitHub is not asked about
        // a sign-in that has ended.
        let ended = record.grant_established_at + self.lives.sign_in;
        if SystemTime::now() >= ended {
            return Ok(Err("the sign-in's life is over".into()));
        }
        let subject = record.subject.as_deref().unwrap_or_default();
        let Some(id) = subject
            .strip_prefix("github:")
            .and_then(|id| id.parse().ok())
        else {
            return Ok(Err("the subject is no GitHub account".into()));
        };
        let admission = self.admission.as_ref();
        let Some(admission) =
            admission.filter(|admission| record.resource == [admission.address.as_str()])
        else {
            return Ok(Err("no broker of the sign-in is admitted to".into()));
        };
        let Some(github) = self.github.as_ref() else {
            return Ok(Err("the issuer has no GitHub App".into()));
        };
        // GitHub asks membership by login, and a login can change.
        let Some(login) = github.login(id).await? else {
            return Ok(Err("GitHub has no such account".into()));
        };
        let (organization, team) = (&admission.organization, &admission.team);
        match github.member(organization, team, &login).await? {
            true => Ok(Ok(login)),
            false => Ok(Err(format!(
                "{login} is no member of {organization}/{team}"
            ))),
        }
    }

    /// Revokes the family of `record`, with a barrier that stands as long as the library
    /// keeps one of its own (oauth-as's `AuthorizationServer::revocation_window`).
    async fn revoke(&self, record: &RefreshTokenRecord) -> Result<u64, String> {
        let config = self.server.config();
        let longest = config.access_token_ttl;
        let longest = longest.max(config.refresh_token_ttl.unwrap_or_default());
        let longest = longest.max(config.refresh_reuse_window);
        let longest = longest.max(config.authorization_code_ttl);
        let now = SystemTime::now();
        let window = RevocationWindow {
            recorded_at: now,
            until: now + longest,
        };
        let revoked = self.store.revoke_token_family(&record.family_id, window);
        revoked.await.map_err(|error| error.to_string())
    }
}
