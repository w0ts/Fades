//! The network for the lookups: one agent, every answer handed back whatever its
//! status, so the clients see a refusal's status and headers.

use std::time::Duration;

use fades_library::retag::client::{Request, Response, Transport};

const TIMEOUT: Duration = Duration::from_secs(20);

/// The real network.
pub struct Http {
    agent: ureq::Agent,
}

impl std::fmt::Debug for Http {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Http").finish_non_exhaustive()
    }
}

impl Default for Http {
    fn default() -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(TIMEOUT))
            .http_status_as_error(false)
            .build()
            .new_agent();
        Self { agent }
    }
}

impl Transport for Http {
    fn send(&self, request: &Request) -> Result<Response, String> {
        let answer = if let Some(json) = &request.json {
            let mut with_body = match request.method {
                "PUT" => self.agent.put(&request.url),
                "DELETE" => self.agent.delete(&request.url).force_send_body(),
                _ => self.agent.post(&request.url),
            };
            for (name, value) in &request.headers {
                with_body = with_body.header(name, value);
            }
            with_body
                .content_type("application/json")
                .send(json.as_str())
        } else if request.method == "POST" {
            let mut post = self.agent.post(&request.url);
            for (name, value) in &request.headers {
                post = post.header(name, value);
            }
            post.send_form(request.form.iter().map(|(k, v)| (k.as_str(), v.as_str())))
        } else if request.method == "DELETE" {
            let mut delete = self.agent.delete(&request.url);
            for (name, value) in &request.headers {
                delete = delete.header(name, value);
            }
            delete.call()
        } else {
            let mut get = self.agent.get(&request.url);
            for (name, value) in &request.headers {
                get = get.header(name, value);
            }
            get.call()
        };
        let mut answer = answer.map_err(|e| e.to_string())?;
        let headers = answer
            .headers()
            .iter()
            .filter_map(|(k, v)| Some((k.as_str().to_owned(), v.to_str().ok()?.to_owned())))
            .collect();
        let body = answer
            .body_mut()
            .read_to_string()
            .map_err(|e| e.to_string())?;
        Ok(Response {
            status: answer.status().as_u16(),
            headers,
            body,
        })
    }

    fn fetch_bytes(
        &self,
        url: &str,
        headers: &[(String, String)],
    ) -> Result<(u16, Vec<u8>), String> {
        let mut get = self.agent.get(url);
        for (name, value) in headers {
            get = get.header(name, value);
        }
        let mut answer = get.call().map_err(|e| e.to_string())?;
        let bytes = answer.body_mut().read_to_vec().map_err(|e| e.to_string())?;
        Ok((answer.status().as_u16(), bytes))
    }
}

/// How the app names itself to the services: a name, a version and a page they
/// can reach.
pub fn user_agent() -> String {
    format!(
        "Fades/{} +{}",
        env!("CARGO_PKG_VERSION"),
        env!("CARGO_PKG_REPOSITORY")
    )
}
