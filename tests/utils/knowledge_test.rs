use crate::common::{setup_db, test_project_layout};
use wp_station::utils::{
    is_knowledge_loaded, load_knowledge, sql_knowdb_list, sql_query, unload_knowledge,
    write_knowdb_config,
};

#[tokio::test]
async fn test_local_knowledge_load_queries_and_rejects_legacy_format() {
    setup_db().await;
    unload_knowledge();

    let layout = test_project_layout();
    let local_config = "version = 2\n\n[default]\nbase_dir = \".\"\n";
    write_knowdb_config(&layout, local_config).expect("write local knowledge config");
    load_knowledge(&layout).expect("load local knowledge provider");

    let result = sql_query("SELECT 1 as value")
        .await
        .expect("query local knowledge database");
    assert_eq!(result.first().map(|field| field.get_name()), Some("value"));

    let tables = sql_knowdb_list()
        .await
        .expect("list local knowledge tables");
    assert!(tables.iter().all(|name| !name.is_empty()));

    unload_knowledge();
    let legacy_config = r#"
version = 2

[provider]
kind = "postgres"
connection_uri = "postgres://user:password@127.0.0.1:5432/test"
pool_size = 1
"#;
    write_knowdb_config(&layout, legacy_config).expect("write legacy knowledge config");
    let error = load_knowledge(&layout).expect_err("legacy provider format should fail");
    assert!(error.to_string().contains("旧版 [provider] 配置格式"));
    unload_knowledge();
}

#[test]
fn test_knowledge_loaded_flags_can_toggle() {
    let _root = crate::common::test_base_root();
    unload_knowledge();
    assert!(!is_knowledge_loaded());
    unload_knowledge();
    assert!(!is_knowledge_loaded());
}
