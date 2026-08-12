//! Event subscription RPC decoding, validation and error mapping.

use console_proto::{
    AckResult, DaemonHealth, DomainEvent, ErrorCode, EventTopic, RpcError, RpcMethod,
    SubscribeParams, SubscribeResult, UnsubscribeParams,
};
use serde_json::{Value, json};

use crate::session::{ClientSession, Outbound};

/// An RPC result plus notifications that must be queued after the response.
pub(crate) struct EventDispatch {
    pub(crate) result: Value,
    pub(crate) follow_up: Vec<Outbound>,
}

pub(crate) fn dispatch(
    method: RpcMethod,
    params: Value,
    session: &ClientSession,
    health: &DaemonHealth,
) -> Result<EventDispatch, RpcError> {
    match method {
        RpcMethod::EventsSubscribe => {
            let params: SubscribeParams = decode(params)?;
            let wants_health = params.topics.contains(&EventTopic::Daemon);
            let subscription_id = session.subscribe(params).map_err(|error| {
                RpcError::new(ErrorCode::Validation, error.message)
                    .with_data(json!({ "field": error.field }))
            })?;
            // A new daemon subscriber learns the authoritative health state
            // immediately instead of waiting for the next transition.
            let follow_up = if wants_health {
                session
                    .notification_for(
                        &subscription_id,
                        DomainEvent::DaemonHealth {
                            health: health.clone(),
                        },
                    )
                    .into_iter()
                    .collect()
            } else {
                Vec::new()
            };
            Ok(EventDispatch {
                result: encode(SubscribeResult { subscription_id })?,
                follow_up,
            })
        }
        RpcMethod::EventsUnsubscribe => {
            let params: UnsubscribeParams = decode(params)?;
            if !session.unsubscribe(&params.subscription_id) {
                return Err(
                    RpcError::new(ErrorCode::NotFound, "subscription was not found")
                        .with_data(json!({ "subscriptionId": params.subscription_id.as_str() })),
                );
            }
            Ok(EventDispatch {
                result: encode(AckResult { accepted: true })?,
                follow_up: Vec::new(),
            })
        }
        _ => Err(RpcError::new(
            ErrorCode::MethodNotFound,
            "method is not an event RPC",
        )),
    }
}

fn decode<T>(params: Value) -> Result<T, RpcError>
where
    T: serde::de::DeserializeOwned,
{
    serde_json::from_value(params).map_err(|error| {
        RpcError::new(ErrorCode::InvalidParams, "invalid method parameters")
            .with_data(json!({ "reason": error.to_string() }))
    })
}

fn encode<T>(result: T) -> Result<Value, RpcError>
where
    T: serde::Serialize,
{
    serde_json::to_value(result).map_err(|error| {
        RpcError::new(ErrorCode::InternalError, "failed to serialize RPC result")
            .with_data(json!({ "reason": error.to_string() }))
    })
}
