use std::time::Duration;

use ureq::Agent;

const TIMEOUT: Duration = Duration::from_secs(300);

/// 外へ HTTP で頼む相手。本文の zip の取得と、合成の依頼に使う。
#[derive(Clone)]
pub struct HttpClient {
    pub(crate) agent: Agent,
}

impl HttpClient {
    /// 環境変数（`HTTPS_PROXY`・`NO_PROXY`）のプロキシを通して頼む。
    pub fn from_env() -> Self {
        let agent = Agent::config_builder()
            .tls_config(
                ureq::tls::TlsConfig::builder()
                    .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                    .build(),
            )
            .timeout_global(Some(TIMEOUT))
            .http_status_as_error(false)
            .build()
            .into();
        HttpClient { agent }
    }

    /// プロキシを通さずに頼む。テストの偽のサーバーに向ける。
    pub fn direct() -> Self {
        let agent = Agent::config_builder()
            .proxy(None)
            .timeout_global(Some(TIMEOUT))
            .http_status_as_error(false)
            .build()
            .into();
        HttpClient { agent }
    }
}
