//! Explicit, stateless chat completions only. No tool calls, redirects, ambient
//! proxy, credentials in the URL or provider-supplied error bodies in history.
use super::*;
use serde_json::{Value, json};
use std::time::Duration;
use ureq::tls::{RootCerts, TlsConfig};

fn endpoint(value: &str) -> Result<ureq::http::Uri, String> {
    let url = value
        .parse::<ureq::http::Uri>()
        .map_err(|_| "模型地址不是有效的完整 URL")?;
    if value.contains(['@', '?', '#', '\\'])
        || url.host().is_none_or(str::is_empty)
        || url.path() == "/"
        || url.authority().is_none_or(|a| a.as_str().contains('%'))
    {
        return Err("请填写完整的聊天接口地址，不含账号、查询参数或片段".into());
    }
    let local = matches!(url.host(), Some("127.0.0.1" | "[::1]" | "localhost"));
    match url.scheme_str() {
        Some("https") => Ok(url),
        Some("http") if local => Ok(url),
        _ => Err("模型接口仅允许 HTTPS 或本机回环 HTTP".into()),
    }
}

impl SmartSettings {
    pub fn check(&self, state: &State) -> Result<(), String> {
        if self.minute >= 1440
            || self.model.len() > 200
            || self.model.contains(char::is_control)
            || self.prompt.len() > 24_576
            || self.endpoint.len() > 2048
        {
            return Err("请核对整理时间、模型名和提示词长度".into());
        }
        if !self.endpoint.is_empty() {
            endpoint(&self.endpoint)?;
        }
        let name = &self.key_env;
        if !name.is_empty()
            && (name.len() > 128
                || name.starts_with(|c: char| c.is_ascii_digit())
                || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_'))
        {
            return Err("这里只能填写 API 密钥的环境变量名，请勿粘贴密钥".into());
        }
        if !self.enabled {
            return if self.scheduled {
                Err("请先授权模型再启用定时整理".into())
            } else {
                Ok(())
            };
        }
        if self.endpoint.is_empty() || self.model.trim().is_empty() {
            return Err("请先设置模型与聊天接口".into());
        }
        if self.projects.is_empty()
            || self
                .projects
                .iter()
                .any(|&id| id == 0 || state.project(id).is_none())
        {
            return Err("请选择可供模型整理的项目".into());
        }
        if self.unbound_project != 0 && !self.projects.contains(&self.unbound_project) {
            return Err("无路径导出需要选择已授权的目标项目".into());
        }
        if !self.native && !self.sources.iter().any(|b| *b) {
            return Err("请选择至少一个会话来源".into());
        }
        if self.sources[4] && (self.source_paths[4].is_empty() || self.unbound_project == 0) {
            return Err("请指定 ChatGPT 导出文件和归属项目".into());
        }
        for (on, path) in self.sources.iter().zip(&self.source_paths) {
            if *on
                && !path.is_empty()
                && (!std::path::Path::new(path).is_absolute() || path.contains('\0'))
            {
                return Err("请使用本机绝对路径".into());
            }
        }
        Ok(())
    }
}

pub(super) fn request(c: &SmartSettings, batch: &smart::Batch) -> Result<String, String> {
    let uri = endpoint(&c.endpoint)?;
    // Use the same explicit provider on the portable MSVC build and on Unix.
    // Avoid mutating the TLS defaults of the rest of the application.
    #[allow(
        deprecated,
        reason = "The portable build uses rustls's ring backend and system trust store without an additional CMake toolchain"
    )]
    let crypto = rustls::crypto::ring::default_provider();
    let tls = TlsConfig::builder()
        .root_certs(RootCerts::PlatformVerifier)
        .unversioned_rustls_crypto_provider(crypto.into())
        .build();
    let agent = ureq::Agent::config_builder()
        .proxy(None)
        .tls_config(tls)
        .http_status_as_error(false)
        .max_redirects(0)
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_global(Some(Duration::from_secs(100)))
        .build()
        .new_agent();
    let payload = json!({"model":c.model,"stream":false,
        "messages":[{"role":"system","content":batch.system},{"role":"user","content":batch.user}]
    });
    let mut req = agent
        .post(uri)
        .header("Content-Type", "application/json")
        .header("Accept", "application/json");
    if !c.key_env.is_empty() {
        let key = std::env::var(&c.key_env)
            .ok()
            .filter(|v| !v.trim().is_empty() && !v.contains(char::is_control))
            .ok_or("未找到可用的模型密钥环境变量，设置后请重启 Winc")?;
        let mut value = ureq::http::HeaderValue::from_str(&format!("Bearer {}", key.trim()))
            .map_err(|_| "密钥格式无效")?;
        value.set_sensitive(true);
        req = req.header("Authorization", value);
    }
    let mut response = req
        .send(payload.to_string().as_bytes())
        .map_err(|_| "无法连接模型，请核对地址、证书和超时设置")?;
    if !response.status().is_success() {
        return Err(format!(
            "模型请求失败，HTTP {}。请核对模型和授权",
            response.status().as_u16()
        ));
    }
    let bytes = response
        .body_mut()
        .with_config()
        .limit(1024 * 1024)
        .read_to_vec()
        .map_err(|_| "模型响应读取失败或超过 1 MiB")?;
    let data: Value = serde_json::from_slice(&bytes).map_err(|_| "模型接口未返回 JSON")?;
    let choice = &data["choices"][0];
    if !matches!(choice["finish_reason"].as_str(), None | Some("stop")) {
        return Err("模型输出被截断或未正常完成".into());
    }
    let answer = choice["message"]["content"]
        .as_str()
        .ok_or("模型未返回文本结果")?
        .trim();
    // Some compatible servers still wrap a JSON-only reply in a code block.
    let fenced = answer
        .strip_prefix("```json")
        .or_else(|| answer.strip_prefix("```"))
        .and_then(|s| s.strip_suffix("```"))
        .map(str::trim);
    Ok(fenced.unwrap_or(answer).to_owned())
}
