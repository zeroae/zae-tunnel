//! The check before an authorization code is exchanged, which the library has no hook for:
//! GitHub is asked again whether the person is admitted, before the library sees the code
//! (spec #360, decision 9). A person can be taken off the team after the issuer gave the
//! code and before the client exchanges it.

use std::time::SystemTime;

use http::StatusCode;
use lambda_http::{Body, Response};
use url::form_urlencoded;

use crate::{
    Issuer,
    renewal::{one, unanswered, unavailable},
    token_error,
};

fn invalid_grant() -> Response<Body> {
    let why = "the sign-in has ended; sign in again";
    token_error(StatusCode::BAD_REQUEST, "invalid_grant", why)
}

impl Issuer {
    /// `None` lets a request to the token endpoint go on to the library; an answer is the
    /// refusal of a code exchange.
    ///
    /// A person no longer admitted is refused for good, and the code is spent. When GitHub
    /// cannot be asked nothing is spent, and the same code is exchanged later, while it
    /// lasts.
    pub(crate) async fn exchange(&self, body: &[u8]) -> Option<Response<Body>> {
        let form: Vec<_> = form_urlencoded::parse(body).into_owned().collect();
        if one(&form, "grant_type").as_deref() != Some("authorization_code") {
            return None;
        }
        let code = one(&form, "code")?;
        let record = match self.store.authorization_code(&code).await {
            Ok(Some(record)) => record,
            // Refused here, not passed on. The library takes a code to check it and puts
            // back one whose exchange it refuses (`authorization_code_token` in oauth-as
            // 1.2.0's src/server.rs): a code that another exchange holds at this moment
            // can be there again when the library takes it, and would be exchanged with
            // nobody asked. The refusal is held by tests/exchange.rs.
            Ok(None) => return Some(invalid_grant()),
            Err(error) => {
                tracing::error!(%error, "an authorization code could not be read");
                return Some(unavailable("the sign-in could not be read; try again"));
            }
        };
        // A code already exchanged is the library's to refuse, and it revokes what the code
        // gave.
        if record.state.minted().is_some() {
            return None;
        }
        // The table may hold a code a while after it expired (store.rs): nobody is asked
        // about one.
        if SystemTime::now() >= record.expires_at {
            return Some(invalid_grant());
        }
        let resource = record.resource.join(" ");
        let subject = record.subject.as_str();
        match self.admitted_now(subject, &record.resource).await {
            Ok(Ok(login)) => {
                tracing::info!(resource, subject, login, "admitted at a code exchange");
                None
            }
            Ok(Err(why)) => {
                tracing::info!(resource, subject, why, "refused at a code exchange");
                if let Err(error) = self.store.spend_authorization_code(&code).await {
                    tracing::error!(%error, "an authorization code could not be spent");
                    return Some(unavailable("the sign-in could not be ended; try again"));
                }
                Some(invalid_grant())
            }
            Err(failed) => Some(unanswered(
                failed,
                &resource,
                subject,
                "GitHub could not be asked at a code exchange",
                "GitHub refused the App at a code exchange",
            )),
        }
    }
}
