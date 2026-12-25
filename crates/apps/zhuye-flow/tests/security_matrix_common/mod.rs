//! 安全越权矩阵集成测试公共夹具。

use std::net::SocketAddr;
use std::path::PathBuf;

use flow_api::{ApiConfig, AppState, build_router};
use flow_domain::CredentialVault;
use flow_storage::{PgStorage, StorageConfig};
use serde_json::{Value, json};
use uuid::Uuid;

pub const TEST_MASTER_KEY: &str = "test-master-key-for-security-matrix-01";

pub fn test_db_url() -> String {
    std::env::var("DATABASE_URL").unwrap_or_else(|_| {
        "postgres://zhuye_flow:zhuye_flow_dev@127.0.0.1:5432/zhuye_flow".to_string()
    })
}

pub async fn spawn_api() -> (String, PgStorage, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let storage = PgStorage::connect(&StorageConfig {
        database_url: test_db_url(),
        artifact_root_dir: dir.path().to_path_buf(),
    })
    .await
    .unwrap();
    storage.migrate().await.unwrap();
    let vault = CredentialVault::from_passphrase_or_hex(TEST_MASTER_KEY, 1).unwrap();
    let cfg = ApiConfig {
        listen_addr: "127.0.0.1:0".parse::<SocketAddr>().unwrap(),
        database_url: test_db_url(),
        artifact_root_dir: PathBuf::from(dir.path()),
        static_dir: None,
        jwt_secret: "test-jwt-secret-for-security-matrix-0001".to_string(),
        master_key: TEST_MASTER_KEY.to_string(),
    };
    let listener = tokio::net::TcpListener::bind(cfg.listen_addr)
        .await
        .unwrap();
    let addr = listener.local_addr().unwrap();
    let app = build_router(AppState {
        storage: storage.clone(),
        vault,
        config: cfg,
    });
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://{addr}"), storage, dir)
}

pub async fn create_user_and_login(
    client: &reqwest::Client,
    base: &str,
    storage: &PgStorage,
    email: &str,
    role: &str,
) -> (Uuid, String, String, reqwest::header::HeaderMap) {
    let pw = "StrongPass123!";
    let hash = flow_api::auth::hash_password_for_cli(pw).unwrap();
    let user = storage
        .users()
        .create_user(email, email, &hash, role)
        .await
        .unwrap();
    let resp = client
        .post(format!("{base}/api/v1/auth/login"))
        .json(&json!({ "email": email, "password": pw }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let headers = resp.headers().clone();
    let body: Value = resp.json().await.unwrap();
    (
        user.id,
        body["access_token"].as_str().unwrap().to_string(),
        body["refresh_token"].as_str().unwrap().to_string(),
        headers,
    )
}
