//! 受控 HTTP 客户端：禁用自动重定向、限制超时与响应体大小，避免插件绕过域名白名单。

use std::time::Duration;

use npx_plugin_api::{HostError, HttpRequest, HttpResponse};
use reqwest::header::{HeaderName, HeaderValue};
use reqwest::redirect::Policy;
use reqwest::{Client, Method};

/// 供宿主 `HostBridge::http_fetch` 复用的一层薄封装。
#[derive(Debug, Clone)]
pub struct SafeHttpClient {
    client: Client,
}

impl SafeHttpClient {
    /// 创建禁用自动重定向的客户端；这样白名单校验只需针对最终请求 URL。
    pub fn new() -> Result<Self, HostError> {
        let client = Client::builder()
            .redirect(Policy::none())
            .build()
            .map_err(|e| HostError::Http(format!("创建 HTTP 客户端失败: {e}")))?;
        Ok(Self { client })
    }

    /// 执行请求，返回状态码与按 UTF-8 宽松解码的文本。
    pub async fn fetch(
        &self,
        request: HttpRequest,
        default_timeout: Duration,
        max_timeout: Duration,
        max_response_bytes: usize,
    ) -> Result<HttpResponse, HostError> {
        let method_text = request
            .method
            .as_deref()
            .unwrap_or("GET")
            .to_ascii_uppercase();
        let method = Method::from_bytes(method_text.as_bytes())
            .map_err(|e| HostError::InvalidArgument(format!("非法 HTTP 方法: {e}")))?;

        let timeout = request
            .timeout_ms
            .filter(|ms| *ms > 0)
            .map(Duration::from_millis)
            .unwrap_or(default_timeout)
            .min(max_timeout);

        let mut builder = self.client.request(method, &request.url).timeout(timeout);

        for (name, value) in &request.headers {
            let header_name = HeaderName::from_bytes(name.as_bytes())
                .map_err(|e| HostError::InvalidArgument(format!("非法请求头名称 `{name}`: {e}")))?;
            let header_value = HeaderValue::from_str(value)
                .map_err(|e| HostError::InvalidArgument(format!("非法请求头值 `{name}`: {e}")))?;
            builder = builder.header(header_name, header_value);
        }
        if let Some(body) = request.body {
            builder = builder.body(body);
        }

        let response = builder
            .send()
            .await
            .map_err(|e| HostError::Http(e.to_string()))?;
        let status = response.status().as_u16();
        if let Some(len) = response.content_length() {
            if len as usize > max_response_bytes {
                return Err(HostError::Http(format!(
                    "响应体过大: {len} 字节超过上限 {max_response_bytes}"
                )));
            }
        }
        let bytes = response
            .bytes()
            .await
            .map_err(|e| HostError::Http(e.to_string()))?;
        if bytes.len() > max_response_bytes {
            return Err(HostError::Http(format!(
                "响应体过大: {} 字节超过上限 {max_response_bytes}",
                bytes.len()
            )));
        }
        Ok(HttpResponse {
            status,
            text: String::from_utf8_lossy(&bytes).into_owned(),
        })
    }
}
