use wp_model_core::model::{DataField, DataRecord, DataType, Value};
use wp_station::utils::oml::{OmlFormatter, convert_record};

fn sample_record() -> DataRecord {
    DataRecord::from(vec![
        DataField::new(DataType::Chars, "http/agent", Value::from("agent")),
        DataField::new(DataType::Chars, "http/request", Value::from("GET /")),
    ])
}

#[test]
fn test_oml_formatter_normalizes_spacing() {
    let formatter = OmlFormatter::new();
    let formatted = formatter
        .format("name:test\nrule:/foo/*\n---\nout = read(src);")
        .expect("format simple oml");
    assert!(formatted.contains("name :"));
    assert!(formatted.contains("rule :"));
}

#[tokio::test]
async fn test_convert_record_transforms_fields() {
    let oml_script = r#"name : sample
rule : /sample/*
---
http_agent = read(http/agent) ;
http_request = read(http/request) ;
"#;
    let record = sample_record();
    let converted = convert_record(oml_script, record)
        .await
        .expect("convert record");
    let http_agent = converted
        .get_field("http_agent")
        .and_then(|field| field.get_value().as_str())
        .unwrap();
    assert_eq!(http_agent, "agent");
}

#[tokio::test]
async fn test_convert_record_invalid_script_returns_error() {
    let record = sample_record();
    let bad_script = "invalid toml here";
    let err = convert_record(bad_script, record)
        .await
        .expect_err("invalid OML should fail");
    assert!(format!("{:?}", err).contains("OML 语法解析错误"));
}

#[test]
fn test_oml_formatter_handles_comments_and_spacing() {
    let formatter = OmlFormatter::new();
    let messy = "name:demo\nrule:/demo/*\n// comment\n---\nvalue = read(raw) ;";
    let output = formatter.format(messy).expect("format with comments");
    assert!(output.contains("value = read(raw);") || output.contains("value = read(raw)"));
    assert!(output.contains("name :"));
}

#[test]
fn test_oml_formatter_or_original_returns_input_on_error() {
    let formatter = OmlFormatter::new();
    let invalid = "name :: ???";
    let output = formatter.format_or_original(invalid);
    assert!(output.contains("name"));
}

#[test]
fn test_oml_formatter_formats_curated_samples() {
    let formatter = OmlFormatter::new();
    let samples = [
        "name : sample\nrule : /sample/*\n---\nhttp_agent = read(http/agent);",
        "name : proxy\nrule : /proxy/*\n// request mapping\n---\nrequest_path = read(http/request);",
    ];

    for sample in samples {
        let formatted = formatter
            .format(sample)
            .unwrap_or_else(|error| panic!("format curated OML sample: {error}"));
        assert!(!formatted.is_empty(), "empty formatted output for {sample}");
    }
}
