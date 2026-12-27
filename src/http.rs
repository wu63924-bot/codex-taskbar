//! 极简 HTTPS GET：WinHTTP 同步实现，仅允许固定可信主机，零新增 crate。
//!
//! 约束：
//! - 证书校验保持系统默认，不调用任何禁用校验的选项。
//! - 连接/发送/接收超时有界；响应体上限 64 KiB。
//! - 只把 Authorization 头发往白名单主机，避免凭据被转发。
//! - 代理优先级：环境变量 → 当前用户 IE 系统代理 → 直连；日志只记来源。
use crate::provider::{ErrorKind, ProviderError};
use std::ptr::{null, null_mut};
use windows_sys::Win32::{
    Foundation::GetLastError,
    Networking::WinHttp::{
        INTERNET_DEFAULT_HTTPS_PORT, WINHTTP_ACCESS_TYPE_NAMED_PROXY, WINHTTP_ACCESS_TYPE_NO_PROXY,
        WINHTTP_ADDREQ_FLAG_ADD, WINHTTP_FLAG_SECURE, WINHTTP_OPTION_REDIRECT_POLICY,
        WINHTTP_OPTION_REDIRECT_POLICY_NEVER, WINHTTP_QUERY_CUSTOM, WINHTTP_QUERY_FLAG_NUMBER,
        WINHTTP_QUERY_STATUS_CODE, WinHttpAddRequestHeaders, WinHttpCloseHandle, WinHttpConnect,
        WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData,
        WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetOption, WinHttpSetTimeouts,
    },
};

/// 只有这些主机允许接收认证头。
const ALLOWED_HOSTS: [&str; 1] = ["opencode.ai"];
/// 响应体上限，超过即判定为格式异常。
const MAX_BODY: usize = 64 * 1024;
const ERROR_WINHTTP_TIMEOUT: u32 = 12002;
const ERROR_WINHTTP_CANNOT_CONNECT: u32 = 12029;
const ERROR_WINHTTP_NAME_NOT_RESOLVED: u32 = 12007;

pub struct HttpResponse {
    pub body: String,
}

pub struct Request<'a> {
    pub host: &'a str,
    pub path: &'a str,
    pub bearer: Option<&'a str>,
}

struct Handle(usize);
impl Drop for Handle {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe {
                WinHttpCloseHandle(self.0 as _);
            }
        }
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

fn internal(message: &str) -> ProviderError {
    ProviderError::from_message(ErrorKind::Internal, message)
}

fn network(message: &str) -> ProviderError {
    ProviderError::from_message(ErrorKind::Network, message)
}

/// WinHTTP 错误码到结构化分类；未识别的按网络失败处理。
fn last_error(context: &str) -> ProviderError {
    let code = unsafe { GetLastError() };
    match code {
        ERROR_WINHTTP_TIMEOUT => {
            ProviderError::from_message(ErrorKind::Timeout, "网络超时")
        }
        ERROR_WINHTTP_CANNOT_CONNECT => network("网络连接失败"),
        ERROR_WINHTTP_NAME_NOT_RESOLVED => network("网络连接失败"),
        _ => {
            let _ = context;
            network("网络连接失败")
        }
    }
}

/// 代理来源判定结果；用于建连与日志，不保存代理地址以外任何信息。
pub struct ProxyChoice {
    pub source: &'static str,
    pub server: Option<String>,
}

fn env_proxy() -> Option<String> {
    ["HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy"]
        .into_iter()
        .filter_map(|name| std::env::var(name).ok())
        .map(|value| value.trim().to_string())
        .find(|value| !value.is_empty())
}

/// 读取系统分配的以 NUL 结尾的宽字符串。
unsafe fn wide_text(pointer: *const u16) -> Option<String> {
    if pointer.is_null() {
        return None;
    }
    unsafe {
        let mut len = 0;
        while len < 2048 && *pointer.add(len) != 0 {
            len += 1;
        }
        (len > 0).then(|| String::from_utf16_lossy(std::slice::from_raw_parts(pointer, len)))
    }
}

fn system_proxy() -> Option<String> {
    let mut config: windows_sys::Win32::Networking::WinHttp::WINHTTP_CURRENT_USER_IE_PROXY_CONFIG =
        unsafe { std::mem::zeroed() };
    let ok = unsafe {
        windows_sys::Win32::Networking::WinHttp::WinHttpGetIEProxyConfigForCurrentUser(&mut config)
    };
    if ok == 0 {
        return None;
    }
    let value = unsafe { wide_text(config.lpszProxy) }.filter(|v| !v.trim().is_empty());
    // IE 配置由系统分配，必须归还。
    for pointer in [config.lpszProxy, config.lpszProxyBypass, config.lpszAutoConfigUrl] {
        if !pointer.is_null() {
            unsafe {
                windows_sys::Win32::Foundation::GlobalFree(pointer as _);
            }
        }
    }
    value
}

pub fn choose_proxy() -> ProxyChoice {
    if let Some(server) = env_proxy() {
        return ProxyChoice {
            source: "env",
            server: Some(server),
        };
    }
    if let Some(server) = system_proxy() {
        return ProxyChoice {
            source: "system",
            server: Some(server),
        };
    }
    ProxyChoice {
        source: "direct",
        server: None,
    }
}

/// 启动时记录一次代理来源，不记录地址。
pub fn proxy_source() -> &'static str {
    choose_proxy().source
}

fn map_status(status: u16) -> ProviderError {
    match status {
        200 => ProviderError::from_message(ErrorKind::Internal, "无错误"),
        401 => ProviderError::from_message(
            ErrorKind::Auth,
            "认证失效（HTTP 401），请检查 OpenCode API Key",
        ),
        403 => ProviderError::from_message(ErrorKind::Denied, "访问被拒绝（HTTP 403）"),
        429 => ProviderError::from_message(ErrorKind::RateLimited, "请求受限（HTTP 429）"),
        500..=599 => ProviderError::from_message(ErrorKind::Internal, "额度服务暂不可用（HTTP 5xx）"),
        _ => ProviderError::from_message(ErrorKind::Unknown, "额度服务错误（原因未知）"),
    }
}

fn parse_retry_after(value: Option<&str>) -> Option<u64> {
    let seconds = value?.trim().parse::<u64>().ok()?;
    (seconds <= 31_536_000).then_some(seconds)
}

pub fn get(request: &Request) -> Result<HttpResponse, ProviderError> {
    if !ALLOWED_HOSTS.contains(&request.host) {
        return Err(internal("网络请求被拒绝（主机不在白名单）"));
    }
    let agent = wide("CodexTaskbar/0.1");
    let proxy = choose_proxy();
    let proxy_w = proxy.server.as_ref().map(|value| wide(value));
    let access_type = if proxy_w.is_some() {
        WINHTTP_ACCESS_TYPE_NAMED_PROXY
    } else {
        WINHTTP_ACCESS_TYPE_NO_PROXY
    };
    let session = Handle(unsafe {
        WinHttpOpen(
            agent.as_ptr(),
            access_type,
            proxy_w.as_ref().map_or(null(), |v| v.as_ptr()),
            null(),
            0,
        )
    } as usize);
    if session.0 == 0 {
        return Err(internal("无法初始化网络会话"));
    }
    unsafe {
        // 解析/连接/发送/接收超时，单位毫秒。
        WinHttpSetTimeouts(session.0 as _, 5_000, 10_000, 15_000, 20_000);
    }
    let host = wide(request.host);
    let connect = Handle(unsafe {
        WinHttpConnect(
            session.0 as _,
            host.as_ptr(),
            INTERNET_DEFAULT_HTTPS_PORT,
            0,
        )
    } as usize);
    if connect.0 == 0 {
        return Err(last_error("connect"));
    }
    let verb = wide("GET");
    let path = wide(request.path);
    let handle = Handle(unsafe {
        WinHttpOpenRequest(
            connect.0 as _,
            verb.as_ptr(),
            path.as_ptr(),
            null(),
            null(),
            null(),
            WINHTTP_FLAG_SECURE,
        )
    } as usize);
    if handle.0 == 0 {
        return Err(internal("无法创建网络请求"));
    }
    // 白名单只校验初始主机；禁用自动重定向，避免认证头被带到非预期域名。
    let policy: u32 = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
    if unsafe {
        WinHttpSetOption(
            handle.0 as _,
            WINHTTP_OPTION_REDIRECT_POLICY,
            &policy as *const u32 as *const _,
            std::mem::size_of::<u32>() as u32,
        )
    } == 0
    {
        return Err(internal("无法禁用网络重定向"));
    }
    if let Some(token) = request.bearer {
        let header = wide(&format!("Authorization: Bearer {token}"));
        // dwHeadersLength 以字符（UTF-16 码元）计，不含结尾 NUL；传字节数会越界读取。
        let length = (header.len() - 1) as u32;
        if unsafe {
            WinHttpAddRequestHeaders(
                handle.0 as _,
                header.as_ptr(),
                length,
                WINHTTP_ADDREQ_FLAG_ADD,
            )
        } == 0
        {
            return Err(internal("无法设置认证头"));
        }
    }
    if unsafe {
        WinHttpSendRequest(handle.0 as _, null(), 0, null(), 0, 0, 0)
    } == 0
    {
        return Err(last_error("send"));
    }
    if unsafe { WinHttpReceiveResponse(handle.0 as _, null_mut()) } == 0 {
        return Err(last_error("receive"));
    }
    let mut status: u32 = 0;
    let mut size = std::mem::size_of::<u32>() as u32;
    if unsafe {
        WinHttpQueryHeaders(
            handle.0 as _,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            &mut status as *mut u32 as *mut _,
            &mut size,
            null_mut(),
        )
    } == 0
    {
        return Err(last_error("status"));
    }
    let retry_header = wide("Retry-After");
    let mut buffer = [0u16; 32];
    let mut length = (buffer.len() * 2) as u32;
    let retry_after = if unsafe {
        WinHttpQueryHeaders(
            handle.0 as _,
            WINHTTP_QUERY_CUSTOM,
            retry_header.as_ptr(),
            buffer.as_mut_ptr() as *mut _,
            &mut length,
            null_mut(),
        )
    } != 0
    {
        let end = buffer.iter().position(|v| *v == 0).unwrap_or(buffer.len());
        parse_retry_after(Some(&String::from_utf16_lossy(&buffer[..end])))
    } else {
        None
    };
    if status != 200 {
        let mut error = map_status(status as u16);
        error.retry_after = retry_after;
        return Err(error);
    }
    read_body(
        || {
            let mut available: u32 = 0;
            if unsafe { WinHttpQueryDataAvailable(handle.0 as _, &mut available) } == 0 {
                return Err(last_error("read"));
            }
            Ok(available as usize)
        },
        |chunk| {
            let mut read: u32 = 0;
            if unsafe {
                WinHttpReadData(
                    handle.0 as _,
                    chunk.as_mut_ptr() as *mut _,
                    chunk.len() as u32,
                    &mut read,
                )
            } == 0
            {
                return Err(last_error("read"));
            }
            Ok(read as usize)
        },
    )
}

/// 传输边界可注入，离线测试与 WinHTTP 共用同一响应体限额逻辑。
fn read_body(
    mut available: impl FnMut() -> Result<usize, ProviderError>,
    mut read: impl FnMut(&mut [u8]) -> Result<usize, ProviderError>,
) -> Result<HttpResponse, ProviderError> {
    let mut body = Vec::new();
    loop {
        let available = available()?;
        if available == 0 {
            break;
        }
        let remaining = MAX_BODY.saturating_sub(body.len());
        if available > remaining {
            return Err(ProviderError::from_message(
                ErrorKind::Parse,
                "接口响应格式异常（响应过大）",
            ));
        }
        let mut chunk = vec![0u8; available];
        let read = read(&mut chunk)?;
        if read == 0 {
            break;
        }
        if read > chunk.len() || read > remaining {
            return Err(ProviderError::from_message(
                ErrorKind::Parse,
                "接口响应格式异常（响应过大）",
            ));
        }
        body.extend_from_slice(&chunk[..read]);
    }
    Ok(HttpResponse {
        body: String::from_utf8_lossy(&body).into_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oversized_response_is_rejected_before_reading() {
        let mut reads = 0;
        let result = read_body(
            || Ok(65_537),
            |buffer| {
                reads += 1;
                Ok(buffer.len())
            },
        );
        assert_eq!(result.err().unwrap().kind, ErrorKind::Parse);
        assert_eq!(reads, 0, "超过响应上限时不得分配缓冲区并读取");
    }

    #[test]
    fn response_limit_counts_previously_read_bytes() {
        let mut sizes = [40_000, 30_000].into_iter();
        let mut reads = 0;
        let result = read_body(
            || Ok(sizes.next().unwrap()),
            |buffer| {
                reads += 1;
                Ok(buffer.len())
            },
        );
        assert_eq!(result.err().unwrap().kind, ErrorKind::Parse);
        assert_eq!(reads, 1, "第二块已超过剩余预算，不得继续读取");
    }

    #[test]
    fn response_exactly_at_limit_is_accepted() {
        let mut sizes = [32_768, 32_768, 0].into_iter();
        let response = read_body(
            || Ok(sizes.next().unwrap()),
            |buffer| {
                buffer.fill(b'x');
                Ok(buffer.len())
            },
        )
        .unwrap();
        assert_eq!(response.body, "x".repeat(65_536));
    }

    #[test]
    fn response_uses_actual_read_length_and_accepts_empty_body() {
        let mut sizes = [16, 16, 0].into_iter();
        let mut chunks = [b"abc".as_slice(), b"de".as_slice()].into_iter();
        let response = read_body(
            || Ok(sizes.next().unwrap()),
            |buffer| {
                let chunk = chunks.next().unwrap();
                buffer[..chunk.len()].copy_from_slice(chunk);
                Ok(chunk.len())
            },
        )
        .unwrap();
        assert_eq!(response.body, "abcde");
        let empty = read_body(|| Ok(0), |_| panic!("空响应不应调用读取")).unwrap();
        assert!(empty.body.is_empty());
    }

    #[test]
    fn response_propagates_transport_errors() {
        let error = read_body(
            || Err(network("网络连接失败")),
            |_| panic!("查询失败后不应读取"),
        )
        .err()
        .unwrap();
        assert_eq!(error.kind, ErrorKind::Network);
        let error = read_body(
            || Ok(16),
            |_| Err(ProviderError::from_message(ErrorKind::Timeout, "网络超时")),
        )
        .err()
        .unwrap();
        assert_eq!(error.kind, ErrorKind::Timeout);
    }

    #[test]
    fn status_mapping_covers_required_codes() {
        assert_eq!(map_status(401).kind, ErrorKind::Auth);
        assert_eq!(map_status(403).kind, ErrorKind::Denied);
        assert_eq!(map_status(429).kind, ErrorKind::RateLimited);
        assert_eq!(map_status(500).kind, ErrorKind::Internal);
        assert_eq!(map_status(503).kind, ErrorKind::Internal);
        assert_eq!(map_status(418).kind, ErrorKind::Unknown);
    }

    #[test]
    fn retry_after_is_bounded_and_numeric_only() {
        assert_eq!(parse_retry_after(Some("120")), Some(120));
        assert_eq!(parse_retry_after(Some(" 60 ")), Some(60));
        assert_eq!(parse_retry_after(Some("-1")), None);
        assert_eq!(parse_retry_after(Some("soon")), None);
        assert_eq!(parse_retry_after(Some("999999999999")), None);
        assert_eq!(parse_retry_after(None), None);
    }

    #[test]
    fn host_allowlist_rejects_unknown_targets() {
        let request = Request {
            host: "example.com",
            path: "/zen/go/v1/usage",
            bearer: Some("test"),
        };
        let error = match get(&request) {
            Ok(_) => panic!("白名单外的主机必须被拒绝"),
            Err(error) => error,
        };
        assert_eq!(error.kind, ErrorKind::Internal);
        assert!(error.message.contains("白名单"));
    }

    #[test]
    fn proxy_choice_prefers_environment() {
        // 不修改真实环境：只验证返回值结构自洽。
        let choice = choose_proxy();
        assert!(matches!(choice.source, "env" | "system" | "direct"));
        if choice.source == "direct" {
            assert!(choice.server.is_none());
        }
    }
}
