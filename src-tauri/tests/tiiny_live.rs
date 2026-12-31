//! Live check against a real Tiiny. Ignored by default.
//!
//! TIINY_API_KEY="$(...)" cargo test --test tiiny_live -- --ignored --nocapture
//!
//! `TIINY_MODEL` (default `openai/gpt-oss-20b`) is loaded and then unloaded.

use std::time::Duration;
use trcaa_lib::ai::provider::create_provider;
use trcaa_lib::ai::{Message, Tool, ToolParameters};
use trcaa_lib::state::ProviderConfig;
use trcaa_lib::tiiny::client::{checked_target, Session};
use trcaa_lib::tiiny::{discovery, net};

#[tokio::test]
#[ignore = "needs a Tiiny device and TIINY_API_KEY"]
async fn discovers_verifies_loads_chats_and_unloads() {
    let key = std::env::var("TIINY_API_KEY").expect("TIINY_API_KEY");
    let model = std::env::var("TIINY_MODEL").unwrap_or_else(|_| "openai/gpt-oss-20b".into());

    let ifaces = net::local_interfaces().unwrap();
    let devices = discovery::discover(&ifaces).await.unwrap();
    println!("discovered: {devices:?}");
    let device = devices.first().expect("no Tiiny found").clone();

    let mut config = ProviderConfig {
        name: "Tiiny".into(),
        provider_type: "tiiny".into(),
        api_url: format!("http://{}", device.address),
        api_key: key.clone(),
        model: model.clone(),
        device_id: Some(device.device_id.clone()),
        ..Default::default()
    };
    let (ip, endpoints) = checked_target(&config.api_url, &ifaces).unwrap();
    let open = || Session::open(endpoints.clone(), ip, Some(&device.device_id), &key);

    let before = open().await.unwrap().status().await.unwrap();
    println!("NPU {} / {}", before.npu_used, before.npu_total);
    let was_loaded = before
        .models
        .iter()
        .any(|m| m.id == model && m.state != "downloaded");
    if !was_loaded {
        open().await.unwrap().load(&model).await.unwrap();
    }
    let mut ready = false;
    for _ in 0..60 {
        let status = open().await.unwrap().status().await.unwrap();
        if status
            .models
            .iter()
            .any(|m| m.id == model && m.state == "running")
        {
            println!("loaded: {:?}", status.models.iter().find(|m| m.id == model));
            ready = true;
            break;
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    }

    assert!(
        ready,
        "{model} did not reach the running state within 5 minutes"
    );

    let provider = create_provider(&config);
    let ask = |text: &str| {
        vec![Message {
            role: "user".into(),
            content: text.into(),
            tool_call_id: None,
            tool_calls: None,
            images: Vec::new(),
        }]
    };
    let listed = provider.list_models(&config).await.unwrap();
    println!("chat models: {listed:?}");

    let reply = provider
        .chat(ask("Reply with exactly: ok"), &config, None)
        .await;
    println!("reply: {reply:?}");

    config.max_tokens = Some(2048);
    let tool = Tool {
        name: "test_tool".into(),
        description: "A test tool. Call it with no arguments.".into(),
        parameters: ToolParameters {
            param_type: "object".into(),
            properties: Default::default(),
            required: vec![],
        },
    };
    let called = provider
        .chat(
            ask("Please call the test_tool function."),
            &config,
            Some(vec![tool]),
        )
        .await;
    println!("tool: {:?}", called.as_ref().map(|r| &r.tool_calls));

    if !was_loaded {
        open().await.unwrap().unload(&model).await.unwrap();
    }
    assert!(reply.unwrap().content.to_lowercase().contains("ok"));
    assert!(called.unwrap().tool_calls.is_some());
}
