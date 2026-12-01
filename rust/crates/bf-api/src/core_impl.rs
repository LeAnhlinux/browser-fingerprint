//! Cài ApiCore cho bf_core::Core. Hàm đồng bộ của Core (SQLite, file) chạy ngoài luồng async.
use crate::server::{ApiCore, GroupQuery};
use async_trait::async_trait;
use bf_core::error::CoreError;
use bf_core::store::{GroupFilter, ProfileFilter};
use bf_core::Core;
use serde::Serialize;
use serde_json::{json, Value};
use std::sync::Arc;

#[derive(Clone)]
pub struct CoreApi(pub Arc<Core>);

fn v<T: Serialize>(x: T) -> Result<Value, CoreError> {
    serde_json::to_value(x).map_err(|e| CoreError::Internal(e.to_string()))
}

impl CoreApi {
    async fn blocking<T: Serialize + Send + 'static>(&self, f: impl FnOnce(&Core) -> Result<T, CoreError> + Send + 'static) -> Result<Value, CoreError> {
        let core = self.0.clone();
        let out = tokio::task::spawn_blocking(move || f(&core)).await.map_err(|e| CoreError::Internal(e.to_string()))??;
        v(out)
    }
}

#[async_trait]
impl ApiCore for CoreApi {
    async fn info(&self) -> Result<Value, CoreError> {
        self.blocking(|c| c.info()).await
    }
    async fn list_profiles(&self, search: Option<String>, group: GroupQuery) -> Result<Value, CoreError> {
        let filter = ProfileFilter {
            search,
            group_id: match group {
                GroupQuery::Any => GroupFilter::Any,
                GroupQuery::None => GroupFilter::None,
                GroupQuery::Id(id) => GroupFilter::Id(id),
            },
        };
        self.blocking(move |c| c.list_profiles(&filter)).await
    }
    async fn get_profile(&self, id: &str) -> Result<Value, CoreError> {
        let id = id.to_string();
        self.blocking(move |c| c.get_profile(&id)).await
    }
    async fn create_profile(&self, input: Value) -> Result<Value, CoreError> {
        self.blocking(move |c| c.create_profile(&input)).await
    }
    async fn update_profile(&self, id: &str, patch: Value) -> Result<Value, CoreError> {
        let id = id.to_string();
        self.blocking(move |c| c.update_profile(&id, &patch)).await
    }
    async fn delete_profile(&self, id: &str) -> Result<Value, CoreError> {
        let id = id.to_string();
        self.blocking(move |c| c.delete_profile(&id).map(|()| json!(null))).await
    }
    async fn launch(&self, id: &str, headless: bool) -> Result<Value, CoreError> {
        v(self.0.launch(id, Some(&json!({ "headless": headless }))).await?)
    }
    async fn stop(&self, id: &str) -> Result<Value, CoreError> {
        self.0.stop(id).await;
        Ok(json!(null))
    }
    async fn measure_fingerprint(&self, id: &str) -> Result<Value, CoreError> {
        v(self.0.measure_fingerprint(id).await?)
    }
    async fn regenerate_fingerprint(&self, id: &str) -> Result<Value, CoreError> {
        let id = id.to_string();
        self.blocking(move |c| c.regenerate_fingerprint(&id)).await
    }
    async fn import_cookies(&self, id: &str, text: String) -> Result<Value, CoreError> {
        v(self.0.import_cookies(id, &Value::String(text)).await?)
    }
    async fn export_cookies(&self, id: &str) -> Result<Value, CoreError> {
        v(self.0.export_cookies(id).await?)
    }
    async fn list_groups(&self) -> Result<Value, CoreError> {
        self.blocking(|c| c.list_groups()).await
    }
    async fn list_proxies(&self) -> Result<Value, CoreError> {
        self.blocking(|c| c.list_proxies()).await
    }
    async fn check_proxy(&self, id: &str) -> Result<Value, CoreError> {
        v(self.0.check_proxy(id).await?)
    }
    async fn capmonster_balance(&self) -> Result<Value, CoreError> {
        v(self.0.capmonster_balance().await?)
    }
    async fn solve_captcha(&self, task: Value, timeout_ms: Option<Value>) -> Result<Value, CoreError> {
        v(self.0.solve_captcha(&task, timeout_ms.as_ref()).await?)
    }
}
