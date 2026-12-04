//! 边车错误：对应 TS 版 `shared/errors.ts` 的 AppError（code + message）。
//!
//! 错误码字符串与 TS 的 `ErrorCode` 逐项一致；工具内部错误会把
//! `{ "error": { "code": ..., "message": ... } }` 作为文本内容返回。

use std::fmt;

/// 边车实际会产生的错误码
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ErrorCode {
    StateFileUnreadable,
    MoodServiceUnavailable,
    InvalidArgument,
    McpDisconnected,
}

impl ErrorCode {
    /// 对外暴露的字符串值
    pub fn as_str(self) -> &'static str {
        match self {
            ErrorCode::StateFileUnreadable => "STATE_FILE_UNREADABLE",
            ErrorCode::MoodServiceUnavailable => "MOOD_SERVICE_UNAVAILABLE",
            ErrorCode::InvalidArgument => "INVALID_ARGUMENT",
            ErrorCode::McpDisconnected => "MCP_DISCONNECTED",
        }
    }
}

/// 统一错误载体：IO/解析失败都包成 AppError，调用方按 code 决定通道
#[derive(Clone, Debug)]
pub struct AppError {
    pub code: ErrorCode,
    pub message: String,
}

impl AppError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn invalid_argument(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::InvalidArgument, message)
    }
}

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for AppError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_match_typescript() {
        assert_eq!(
            ErrorCode::StateFileUnreadable.as_str(),
            "STATE_FILE_UNREADABLE"
        );
        assert_eq!(
            ErrorCode::MoodServiceUnavailable.as_str(),
            "MOOD_SERVICE_UNAVAILABLE"
        );
        assert_eq!(ErrorCode::InvalidArgument.as_str(), "INVALID_ARGUMENT");
        assert_eq!(ErrorCode::McpDisconnected.as_str(), "MCP_DISCONNECTED");
    }

    #[test]
    fn display_uses_message() {
        let error = AppError::invalid_argument("参数 limit 必须是数字");
        assert_eq!(error.to_string(), "参数 limit 必须是数字");
    }
}
