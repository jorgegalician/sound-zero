//! Errors from refined constructors, the reducer and `AppState::validate`.

use sz_protocol::ChannelPair;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DomainError {
    EmptyIdentifier(&'static str),
    UnsupportedSchema(u32),
    InvalidPrimaryCount(usize),
    DuplicateInputId(String),
    DuplicateOutputId(String),
    UnknownInput(String),
    UnknownOutput(String),
    UnknownPreset(String),
    CannotRemovePrimaryOutput,
    CannotRemoveSystemInput,
    HardwareInputOnly,
    SendChannelsOutOfRange(ChannelPair),
    PrimaryCannotMirror,
    OutputMirrorsPrimary(String),
    RouteNotConnected {
        output_id: String,
        input_id: String,
    },
    TooManyHardwareInputs(usize),
    OverlappingOutputChannels {
        first: ChannelPair,
        second: ChannelPair,
    },
    OverlappingInputChannels {
        first: ChannelPair,
        second: ChannelPair,
    },
    ConsentRequired,
    PluginBlockedBySafeMode(String),
}
