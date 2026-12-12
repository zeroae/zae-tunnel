//! API Gateway's JWT authorizer, as the construct configures it in front of a broker at an
//! issuer outside its deployment (`packages/zae-tunnel-cdk/src/broker.ts`): it takes a
//! token signed by a key the issuer publishes at the `jwks_uri` of its OpenID
//! configuration, of that issuer, for one of the broker's addresses, unexpired, with the
//! broker's scope. It works with any issuer by its address. The joined world at the issuer
//! that ships takes it in (`issuer_world.rs`), and so does the broker's world at an
//! independent issuer (`crates/zae-tunnel-broker/examples/at_an_independent_issuer`).

use serde_json::Value;

/// The token's claims, where the authorizer takes it for a broker at `addresses` of
/// `issuer` whose calls need `scope`, reading the issuer's keys with `http`: or why it
/// does not.
pub async fn checked(
    http: &reqwest::Client,
    issuer: &str,
    addresses: &[String],
    scope: &str,
    token: &str,
) -> Result<Value, String> {
    let get = async |url: &str| -> Result<Value, String> {
        let answer = http.get(url).send().await.map_err(|e| e.to_string())?;
        let text = answer.text().await.map_err(|e| e.to_string())?;
        serde_json::from_str(&text).map_err(|e| e.to_string())
    };
    // The authorizer reads OpenID Connect's configuration of the issuer, and its keys.
    let configuration = get(&format!("{issuer}/.well-known/openid-configuration")).await?;
    let keys = configuration["jwks_uri"].as_str().ok_or("no jwks_uri")?;
    let keys = get(keys).await?;
    let header = jsonwebtoken::decode_header(token).map_err(|e| e.to_string())?;
    let keys = keys["keys"].as_array().ok_or("no keys")?;
    let key = keys
        .iter()
        .find(|key| key["kid"].as_str() == header.kid.as_deref());
    let key = key.ok_or("no key of the issuer's signed it")?;
    let n = key["n"].as_str().ok_or("no n")?;
    let e = key["e"].as_str().ok_or("no e")?;
    let key = jsonwebtoken::DecodingKey::from_rsa_components(n, e).map_err(|e| e.to_string())?;
    let mut validation = jsonwebtoken::Validation::new(jsonwebtoken::Algorithm::RS256);
    validation.set_audience(addresses);
    validation.set_issuer(&[issuer]);
    validation.set_required_spec_claims(&["exp", "iss", "aud"]);
    let claims = jsonwebtoken::decode::<Value>(token, &key, &validation);
    let claims = claims.map_err(|e| e.to_string())?.claims;
    let scopes = claims["scope"].as_str().unwrap_or_default();
    if !scopes.split(' ').any(|given| given == scope) {
        return Err(format!("the scope is {scopes:?}, not {scope}"));
    }
    Ok(claims)
}
