use console_proto::{
    EmptyParams, ErrorCode, EventNotification, JsonRpcNotification, JsonRpcRequest,
    JsonRpcResponse, RequestId, RpcError, RpcMethod, verify_types,
};
use serde_json::json;

#[test]
fn request_round_trips_with_the_json_rpc_shape() {
    let request = JsonRpcRequest::new(
        RequestId::from("request-1"),
        RpcMethod::SystemPing.as_str(),
        EmptyParams {},
    );

    let value = serde_json::to_value(&request).expect("request should serialize");
    assert_eq!(value["jsonrpc"], "2.0");
    assert_eq!(value["id"], "request-1");
    assert_eq!(value["method"], "system.ping");
    assert_eq!(value["params"], json!({}));

    let decoded: JsonRpcRequest<EmptyParams> =
        serde_json::from_value(value).expect("request should deserialize");
    assert_eq!(decoded, request);
}

#[test]
fn error_response_is_mutually_exclusive_with_success() {
    let error = RpcError::new(ErrorCode::Validation, "invalid project path")
        .with_data(json!({ "field": "rootPath" }));
    let response =
        JsonRpcResponse::<EmptyParams>::failure(Some(RequestId::from("request-2")), error);

    let value = serde_json::to_value(response).expect("response should serialize");
    assert_eq!(value["jsonrpc"], "2.0");
    assert_eq!(value["error"]["code"], ErrorCode::Validation.value());
    assert_eq!(value["error"]["data"]["field"], "rootPath");
    assert!(value.get("result").is_none());
}

#[test]
fn method_names_serialize_to_their_stable_wire_values() {
    for method in RpcMethod::ALL {
        let encoded = serde_json::to_value(method).expect("method should serialize");
        assert_eq!(encoded, method.as_str());
        assert_eq!(method.as_str().parse(), Ok(method));
    }
}

#[test]
fn notification_has_no_request_identifier() {
    let notification = JsonRpcNotification::<EventNotification>::new(
        "event",
        EventNotification {
            subscription_id: "subscription-1".into(),
            topic: "daemon".to_owned(),
            occurred_at: "2026-07-29T00:00:00Z".into(),
            event: console_proto::DomainEvent::DaemonHealth {
                health: console_proto::DaemonHealth {
                    state: console_proto::DaemonHealthState::Ready,
                    message: None,
                },
            },
        },
    );

    let value = serde_json::to_value(notification).expect("notification should serialize");
    assert!(value.get("id").is_none());
    assert_eq!(value["params"]["type"], "daemon.health");
}

#[test]
fn generated_bindings_are_current() {
    let output_directory =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../src/api/generated");
    verify_types(output_directory).expect("run `pnpm protocol:generate` to refresh bindings");
}

#[test]
fn event_payload_fields_use_camel_case() {
    let event = console_proto::DomainEvent::CommandDeleted {
        project_id: "project-1".into(),
        command_id: "command-1".into(),
    };

    let value = serde_json::to_value(event).expect("event should serialize");
    assert_eq!(value["payload"]["projectId"], "project-1");
    assert_eq!(value["payload"]["commandId"], "command-1");
    assert!(value["payload"].get("project_id").is_none());
}
