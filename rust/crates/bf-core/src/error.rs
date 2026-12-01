use thiserror::Error;

/// Lỗi của lõi. `User` mang thông báo tiếng Việt cho người dùng (giữ nguyên chữ như bản Node);
/// `Internal` là lỗi hệ thống, không bao giờ đưa chi tiết ra ngoài API.
#[derive(Debug, Clone, Error)]
pub enum CoreError {
    #[error("{0}")]
    User(String),
    #[error("lỗi nội bộ: {0}")]
    Internal(String),
}

pub type Result<T> = std::result::Result<T, CoreError>;

impl CoreError {
    pub fn user(msg: impl Into<String>) -> Self {
        CoreError::User(msg.into())
    }
}

impl From<rusqlite::Error> for CoreError {
    fn from(e: rusqlite::Error) -> Self {
        CoreError::Internal(e.to_string())
    }
}

impl From<serde_json::Error> for CoreError {
    fn from(e: serde_json::Error) -> Self {
        CoreError::Internal(e.to_string())
    }
}

impl From<crate::engine::EngineError> for CoreError {
    fn from(e: crate::engine::EngineError) -> Self {
        CoreError::User(e.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn engine_error_maps_to_user() {
        let e: CoreError = crate::engine::EngineError("Cài nhân thất bại: x".into()).into();
        assert!(matches!(&e, CoreError::User(m) if m == "Cài nhân thất bại: x"));
    }
    #[test]
    fn user_error_shows_message_verbatim() {
        assert_eq!(CoreError::user("Không tìm thấy hồ sơ").to_string(), "Không tìm thấy hồ sơ");
    }
}
