pub mod adapter;
pub mod pipe_transport;
pub mod plugin;

pub use adapter::{AgileCapsuleIpcBridge, CapsuleEventSink, CapsuleHostEvent};
pub use pipe_transport::{
    CapsuleInboundCommand, NamedPipeCapsuleBridgeClient, NamedPipeCapsuleServer,
};
pub use plugin::{P2PRemotePcPlugin, PluginRuntimeConfig};
