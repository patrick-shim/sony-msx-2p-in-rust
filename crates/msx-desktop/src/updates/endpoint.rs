//! Only fixed GitHub API routes may request credentials.
use super::{network::allowed_redirect, release::REPOSITORY};
use std::{env::VarError, num::NonZeroU64};
use ureq::{Agent, RequestBuilder, http::HeaderValue, typestate::WithoutBody};

pub(super) const TOKEN: &str = "MSX_STUDIO_GITHUB_TOKEN";

#[derive(Clone, Copy)]
pub(super) enum Endpoint<'a> {
    Latest,
    Asset(NonZeroU64),
    Redirect(&'a str),
}

impl Endpoint<'_> {
    pub fn prepare(
        self,
        client: &Agent,
        token: impl FnOnce() -> Result<String, VarError>,
    ) -> Result<RequestBuilder<WithoutBody>, &'static str> {
        let api = format!("https://api.github.com/repos/{REPOSITORY}/releases");
        let binary = "application/octet-stream";
        let (url, accept) = match self {
            Self::Latest => (format!("{api}/latest"), "application/vnd.github+json"),
            Self::Asset(id) => (format!("{api}/assets/{id}"), binary),
            Self::Redirect(url) if allowed_redirect(url) => (url.to_owned(), binary),
            Self::Redirect(_) => return Err("Untrusted installer redirect."),
        };
        let request = client
            .get(url)
            .header("Accept", accept)
            .header("Accept-Encoding", "identity");
        if matches!(self, Self::Redirect(_)) {
            return Ok(request);
        }
        let invalid = "Invalid MSX_STUDIO_GITHUB_TOKEN.";
        let secret = match token() {
            Err(VarError::NotPresent) => return Ok(request),
            Ok(value)
                if (1..=512).contains(&value.len())
                    && value.bytes().all(|b| b.is_ascii_graphic()) =>
            {
                value
            }
            _ => return Err(invalid),
        };
        let mut value = HeaderValue::from_str(&format!("Bearer {secret}")).map_err(|_| invalid)?;
        value.set_sensitive(true);
        Ok(request.header("Authorization", value))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authentication_is_optional_sensitive_and_only_for_fixed_api_routes() {
        let agent = Agent::config_builder().max_redirects(0).build().new_agent();
        for (endpoint, path) in [
            (Endpoint::Latest, "latest"),
            (Endpoint::Asset(NonZeroU64::new(42).unwrap()), "assets/42"),
        ] {
            let req = endpoint
                .prepare(&agent, || Ok("test_value".into()))
                .unwrap();
            let value = &req.headers_ref().unwrap()["authorization"];
            assert_eq!(value, "Bearer test_value");
            assert!(value.is_sensitive());
            assert_eq!(
                req.uri_ref().unwrap().to_string(),
                format!("https://api.github.com/repos/{REPOSITORY}/releases/{path}")
            );
            let anonymous = endpoint
                .prepare(&agent, || Err(VarError::NotPresent))
                .unwrap();
            assert!(
                anonymous
                    .headers_ref()
                    .unwrap()
                    .get("authorization")
                    .is_none()
            );
            assert!(
                endpoint
                    .prepare(&agent, || Ok("bad\r\nvalue".into()))
                    .is_err()
            );
        }
        let redirect =
            Endpoint::Redirect("https://release-assets.githubusercontent.com/download?signed=1");
        let req = redirect
            .prepare(&agent, || panic!("must not read credentials"))
            .unwrap();
        assert!(req.headers_ref().unwrap().get("authorization").is_none());
        assert!(
            Endpoint::Redirect("https://api.github.com/repos/other/project")
                .prepare(&agent, || panic!("untrusted redirect"))
                .is_err()
        );
    }
}
