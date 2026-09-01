//! JSON-RPC 2.0 wire envelopes and stable error codes.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

use crate::JSON_RPC_VERSION;

/// A JSON-RPC request identifier. Null identifiers are reserved for malformed requests.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(untagged)]
pub enum RequestId {
    Number(i64),
    String(String),
}

impl From<i64> for RequestId {
    fn from(value: i64) -> Self {
        Self::Number(value)
    }
}

impl From<String> for RequestId {
    fn from(value: String) -> Self {
        Self::String(value)
    }
}

impl From<&str> for RequestId {
    fn from(value: &str) -> Self {
        Self::String(value.to_owned())
    }
}

/// A JSON-RPC request with typed parameters.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct JsonRpcRequest<P> {
    pub jsonrpc: String,
    pub id: RequestId,
    pub method: String,
    pub params: P,
}

impl<P> JsonRpcRequest<P> {
    /// Creates a request using the supported JSON-RPC version.
    pub fn new(id: impl Into<RequestId>, method: impl Into<String>, params: P) -> Self {
        Self {
            jsonrpc: JSON_RPC_VERSION.to_owned(),
            id: id.into(),
            method: method.into(),
            params,
        }
    }
}

/// A JSON-RPC notification with typed parameters.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct JsonRpcNotification<P> {
    pub jsonrpc: String,
    pub method: String,
    pub params: P,
}

impl<P> JsonRpcNotification<P> {
    /// Creates a notification using the supported JSON-RPC version.
    pub fn new(method: impl Into<String>, params: P) -> Self {
        Self {
            jsonrpc: JSON_RPC_VERSION.to_owned(),
            method: method.into(),
            params,
        }
    }
}

/// Successful JSON-RPC response.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct JsonRpcSuccess<R> {
    pub jsonrpc: String,
    pub id: RequestId,
    pub result: R,
}

/// Failed JSON-RPC response. The identifier is null when a request could not be identified.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct JsonRpcFailure {
    pub jsonrpc: String,
    pub id: Option<RequestId>,
    pub error: RpcError,
}

/// A JSON-RPC response is exactly one success or failure shape.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(untagged)]
pub enum JsonRpcResponse<R> {
    Success(JsonRpcSuccess<R>),
    Failure(JsonRpcFailure),
}

impl<R> JsonRpcResponse<R> {
    /// Creates a successful response.
    pub fn success(id: impl Into<RequestId>, result: R) -> Self {
        Self::Success(JsonRpcSuccess {
            jsonrpc: JSON_RPC_VERSION.to_owned(),
            id: id.into(),
            result,
        })
    }

    /// Creates a failed response.
    pub fn failure(id: Option<RequestId>, error: RpcError) -> Self {
        Self::Failure(JsonRpcFailure {
            jsonrpc: JSON_RPC_VERSION.to_owned(),
            id,
            error,
        })
    }
}

/// Stable JSON-RPC and application-specific error codes.
#[derive(Clone, Copy, Debug, Eq, PartialEq, TS)]
#[repr(i32)]
#[ts(repr(enum))]
pub enum ErrorCode {
    ParseError = -32700,
    InvalidRequest = -32600,
    MethodNotFound = -32601,
    InvalidParams = -32602,
    InternalError = -32603,
    Unauthenticated = -32001,
    IncompatibleProtocol = -32002,
    NotFound = -32004,
    Conflict = -32009,
    Validation = -32022,
    ServerUnavailable = -32050,
    ProcessFailure = -32100,
    StorageFailure = -32200,
    SshFailure = -32300,
    SftpFailure = -32400,
    /// The file exceeds the in-app edit size cap; download it instead.
    FileTooLarge = -32401,
}

impl ErrorCode {
    /// Returns the numeric value sent on the wire.
    pub const fn value(self) -> i32 {
        self as i32
    }
}

/// Error object carried by a failed response.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct RpcError {
    pub code: i32,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub data: Option<Value>,
}

impl RpcError {
    /// Creates an error with no diagnostic data.
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code: code.value(),
            message: message.into(),
            data: None,
        }
    }

    /// Adds structured, non-sensitive diagnostic data.
    pub fn with_data(mut self, data: Value) -> Self {
        self.data = Some(data);
        self
    }
}
