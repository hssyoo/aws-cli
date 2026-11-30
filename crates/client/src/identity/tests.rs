use super::*;
use crate::credentials::CredentialError;

#[derive(Debug)]
struct Source(Result<Option<SigningCredentials>, CredentialError>);

impl CredentialSource for Source {
    fn credentials(&self) -> Result<Option<SigningCredentials>, CredentialError> {
        self.0.clone()
    }
    fn method(&self) -> Option<&'static str> {
        Some("env")
    }
}

fn keys() -> SigningCredentials {
    SigningCredentials {
        access_key_id: "AKID".into(),
        secret_access_key: "SECRET".into(),
        session_token: None,
        account_id: Some("123456789012".into()),
    }
}

#[test]
fn a_credential_source_resolves_its_credentials_as_the_identity() {
    let source = Source(Ok(Some(keys())));
    assert!(matches!(
        source.resolve_identity(),
        Ok(Some(Identity::Credentials(found))) if found == keys()
    ));
    assert_eq!(ResolveIdentity::method(&source), Some("env"));
}

#[test]
fn none_found_is_no_identity_and_a_failed_refresh_keeps_its_text() {
    assert!(matches!(Source(Ok(None)).resolve_identity(), Ok(None)));
    let failing = Source(Err(CredentialError(
        "Error when retrieving credentials".into(),
    )));
    assert!(matches!(
        failing.resolve_identity(),
        Err(CallError::Credentials(text)) if text == "Error when retrieving credentials"
    ));
}

#[test]
fn a_source_upcasts_to_the_identity_slot() {
    let source: std::sync::Arc<dyn CredentialSource> = std::sync::Arc::new(Source(Ok(None)));
    let slot: std::sync::Arc<dyn ResolveIdentity> = source;
    assert_eq!(slot.method(), Some("env"));
}

#[test]
fn the_anonymous_resolver_names_no_provider() {
    let resolver = AnonymousIdentityResolver;
    assert!(matches!(
        resolver.resolve_identity(),
        Ok(Some(Identity::Anonymous))
    ));
    assert_eq!(resolver.method(), None);
}

#[test]
fn an_identitys_debug_names_no_secret() {
    let shown = format!("{:?}", Identity::Credentials(keys()));
    assert!(shown.contains("AKID"));
    assert!(!shown.contains("SECRET"));
}

/// Each scheme asks its own resolver, a later one for a scheme replaces
/// the earlier, and a scheme with none finds no identity.
#[test]
fn resolvers_are_keyed_by_scheme() {
    let env: std::sync::Arc<dyn ResolveIdentity> = std::sync::Arc::new(Source(Ok(Some(keys()))));
    let anonymous: std::sync::Arc<dyn ResolveIdentity> =
        std::sync::Arc::new(AnonymousIdentityResolver);
    let resolvers = IdentityResolvers::default()
        .with(AuthSchemeId::SIGV4, std::sync::Arc::clone(&anonymous))
        .with(AuthSchemeId::SIGV4, env)
        .with(AuthSchemeId::NO_AUTH, anonymous);
    assert!(matches!(
        resolvers.get(AuthSchemeId::SIGV4).resolve_identity(),
        Ok(Some(Identity::Credentials(found))) if found == keys()
    ));
    assert_eq!(resolvers.get(AuthSchemeId::SIGV4).method(), Some("env"));
    assert!(matches!(
        resolvers.get(AuthSchemeId::NO_AUTH).resolve_identity(),
        Ok(Some(Identity::Anonymous))
    ));
    let missing = resolvers.get(AuthSchemeId::S3_SIGV4);
    assert!(matches!(missing.resolve_identity(), Ok(None)));
    assert_eq!(missing.method(), None);
}

#[test]
fn a_tokens_debug_names_no_token() {
    let token = Identity::Token(Token {
        token: "MARKER-bearer".into(),
        expiry: None,
    });
    let shown = format!("{token:?}");
    assert!(
        shown.contains("Token") && !shown.contains("MARKER"),
        "{shown}"
    );
}
